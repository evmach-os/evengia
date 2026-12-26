//! Comportamento de inimigos: patrulha, percepção (visão com oclusão e audição), perseguição,
//! ataque, distância mínima, cobertura, recuo, aviso ao grupo e fases de chefe. O caminho é da
//! navegação (ação `andar_ate`); num mundo sem a extensão `nav`, anda em linha reta com colisão.

use super::GameRuntime;
use super::exec::Ctx;
use super::fisica::{Capsula, capsula};
use super::jog::{EstadoInimigo, ModoInimigo, PedidoAtaque};
use crate::rules::{GameRules, InimigoDef, ModoArma};
use glam::{Vec2, Vec3};
use sim_core::Dim;
use world::{InputEvent, Value, ValueMap, World, WorldEvent};

/// Intervalo entre percepções de um inimigo, s.
const PERCEPCAO_S: f64 = 0.15;
/// Intervalo mínimo entre ordens de andar repetidas, s.
const ORDEM_S: f64 = 0.4;
/// Velocidade base sem a extensão de navegação, m/s.
const VELOCIDADE_SEM_NAV: f32 = 3.0;

fn plano(v: Vec3) -> Vec3 {
    Vec3::new(v.x, 0.0, v.z)
}

/// Distância em que a arma alcança o alvo, m.
fn alcance_da_arma(w: &World<GameRules>, m: &ModoArma) -> f32 {
    match m {
        ModoArma::CorpoACorpo { alcance, .. } => *alcance * 0.85,
        ModoArma::Raio { alcance, .. } => *alcance * 0.8,
        ModoArma::Projetil { projetil, .. } => w
            .game
            .projetil(projetil)
            .map_or(10.0, |p| (p.velocidade * p.vida_s * 0.6).min(25.0)),
    }
}

impl GameRuntime {
    /// Manda a entidade andar até um ponto (ou parar, com `None`).
    pub(crate) fn mandar_andar(
        &mut self,
        w: &mut World<GameRules>,
        id: &str,
        destino: Option<Vec3>,
        velocidade: f32,
        distancia: f32,
    ) {
        if w.extension_names().iter().any(|n| n == "nav") {
            let mut params = ValueMap::new();
            match destino {
                Some(d) => {
                    let velocidade = velocidade * self.fator_de_velocidade(w, id);
                    params.insert("destino".into(), Value::Vec3(d));
                    params.insert("velocidade".into(), Value::Float(velocidade as f64));
                    params.insert("distancia".into(), Value::Float(distancia as f64));
                }
                None => {
                    params.insert("parar".into(), Value::Bool(true));
                }
            }
            let ordem = InputEvent::Acao {
                entidade: id.to_string(),
                acao: "andar_ate".into(),
                valor: 1.0,
                eixo: Vec2::ZERO,
                params,
            };
            if let Err(e) = w.apply_input(&ordem) {
                self.erro(w, id, format!("andar_ate: {e}"));
            }
            return;
        }
        let (Some(d), Some(p)) = (destino, w.entity_position(id)) else {
            return;
        };
        let falta = plano(d - p);
        let passo =
            VELOCIDADE_SEM_NAV * velocidade * self.fator_de_velocidade(w, id) * w.sim.config.dt;
        let dist = falta.length() - distancia;
        if dist > 0.01 {
            self.deslocar(w, id, falta.normalize_or_zero() * passo.min(dist));
        }
    }

    fn mudar_modo(
        &mut self,
        w: &mut World<GameRules>,
        id: &str,
        st: &mut EstadoInimigo,
        novo: ModoInimigo,
    ) {
        if st.modo == novo {
            return;
        }
        w.emit(
            WorldEvent::new("enemy.state", id, &st.alvo)
                .with("de", st.modo.nome())
                .with("para", novo.nome()),
        );
        st.modo = novo;
        st.desde = w.sim.time;
        st.destino = None;
    }

    /// Anda, repetindo a ordem só quando o destino muda ou de tempos em tempos.
    fn ir(
        &mut self,
        w: &mut World<GameRules>,
        id: &str,
        st: &mut EstadoInimigo,
        destino: Vec3,
        velocidade: f32,
        distancia: f32,
    ) {
        let agora = w.sim.time;
        let com_nav = w.extension_names().iter().any(|n| n == "nav");
        let mudou = st.destino.is_none_or(|d| d.distance(destino) > 0.7);
        if com_nav && !mudou && agora < st.ordem_em {
            return;
        }
        if com_nav && !mudou && matches!(st.modo, ModoInimigo::Patrulha | ModoInimigo::Voltar) {
            // rota fixa: a navegação replaneja sozinha
            return;
        }
        st.destino = Some(destino);
        st.ordem_em = agora + ORDEM_S;
        self.mandar_andar(w, id, Some(destino), velocidade, distancia);
    }

    fn parar(&mut self, w: &mut World<GameRules>, id: &str, st: &mut EstadoInimigo) {
        if st.destino.take().is_some() {
            self.mandar_andar(w, id, None, 1.0, 0.0);
        }
    }

    fn encarar(&mut self, w: &mut World<GameRules>, id: &str, ponto: Vec3) {
        let mut params = ValueMap::new();
        params.insert("ponto".into(), Value::Vec3(ponto));
        let olhar = InputEvent::Acao {
            entidade: id.to_string(),
            acao: "olhar".into(),
            valor: 1.0,
            eixo: Vec2::ZERO,
            params: params.clone(),
        };
        if let Err(e) = w.apply_input(&olhar) {
            self.erro(w, id, format!("olhar: {e}"));
        }
        self.ouvir_olhar(w, id, &params);
    }

    /// O inimigo vê a cápsula do alvo agora.
    fn enxerga(
        &self,
        w: &World<GameRules>,
        d: &InimigoDef,
        id: &str,
        eu: &Capsula,
        alvo: &str,
        c: &Capsula,
        atento: bool,
    ) -> bool {
        let delta = c.centro() - eu.olhos();
        let agachado = w
            .acoes
            .get(alvo)
            .and_then(|m| m.get("agachar"))
            .is_some_and(|a| a.valor >= 0.5);
        let alcance = d.visao * if agachado && !atento { 0.6 } else { 1.0 };
        if delta.length() > alcance {
            return false;
        }
        let frente = plano(self.olhar_de(w, id)).normalize_or(Vec3::Z);
        let cos = (d.campo_graus.clamp(0.0, 360.0) * 0.5).to_radians().cos();
        let no_campo = plano(delta).normalize_or(frente).dot(frente) >= cos;
        // colado nas costas também percebe
        if !atento && !no_campo && plano(delta).length() > 1.2 {
            return false;
        }
        self.linha_livre(w, eu.olhos(), c.olhos(), id, alvo)
            || self.linha_livre(w, eu.olhos(), c.centro(), id, alvo)
    }

    /// Alvos possíveis, do mais perto ao mais longe.
    fn alvos_de(
        &self,
        w: &World<GameRules>,
        d: &InimigoDef,
        id: &str,
        de: Vec3,
    ) -> Vec<(String, Capsula)> {
        let jogador = crate::regiao::jogador_id(w);
        let mut v: Vec<(String, Capsula)> = w
            .entities
            .values()
            .filter(|e| e.vivo && e.id != id && !self.em_respiro(w, &e.id))
            .filter(|e| {
                e.tags.contains(&d.alvo)
                    || (d.alvo == "jogador" && jogador.as_deref() == Some(e.id.as_str()))
            })
            .filter_map(|e| capsula(w, &e.id, self.combatente(w, &e.id)).map(|c| (e.id.clone(), c)))
            .collect();
        v.sort_by(|a, b| {
            a.1.distancia(de)
                .total_cmp(&b.1.distancia(de))
                .then_with(|| a.0.cmp(&b.0))
        });
        v
    }

    /// Som hostil mais próximo que o inimigo escutou no último passo.
    fn escuta(
        &self,
        d: &InimigoDef,
        eu: &Capsula,
        alvos: &[(String, Capsula)],
    ) -> Option<(String, Vec3)> {
        if d.audicao <= 0.0 {
            return None;
        }
        self.eventos_passo
            .iter()
            .filter(|e| e.tipo == "audio.play")
            .filter_map(|e| {
                let alcance = e.dados.get("alcance").and_then(Value::as_f32)? * d.audicao;
                let pos = e.dados.get("pos").and_then(Value::as_vec3)?;
                let quem = alvos.iter().find(|(a, _)| *a == e.origem)?;
                let dist = pos.distance(eu.olhos());
                (alcance > 0.0 && dist <= alcance).then(|| (dist, quem.0.clone(), pos))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, id, pos)| (id, pos))
    }

    /// Faz um inimigo saber do alvo.
    fn alertar_um(
        &mut self,
        w: &mut World<GameRules>,
        id: &str,
        alvo: &str,
        pos: Vec3,
        motivo: &str,
    ) {
        if self.em_respiro(w, alvo) {
            return;
        }
        let agora = w.sim.time;
        let Some(mut st) = self.jog.inimigos.get(id).cloned() else {
            return;
        };
        st.alvo = alvo.to_string();
        st.visto = pos;
        st.visto_em = agora;
        if matches!(
            st.modo,
            ModoInimigo::Patrulha | ModoInimigo::Voltar | ModoInimigo::Procurar
        ) {
            self.mudar_modo(w, id, &mut st, ModoInimigo::Perseguir);
            w.emit(WorldEvent::new("enemy.alert", id, alvo).with("motivo", motivo));
        }
        self.jog.inimigos.insert(id.to_string(), st);
    }

    /// Avisa os inimigos de um grupo (vazio = todos) sobre uma entidade.
    pub(crate) fn alertar_grupo(&mut self, w: &mut World<GameRules>, grupo: &str, alvo: &str) {
        let Some(pos) = w.entity_position(alvo) else {
            return;
        };
        for (id, d) in self.inimigos_vivos(w) {
            if grupo.is_empty() || d.grupo == grupo {
                self.alertar_um(w, &id, alvo, pos, "aviso");
            }
        }
    }

    fn inimigos_vivos(&self, w: &World<GameRules>) -> Vec<(String, InimigoDef)> {
        if w.game.inimigos.is_empty() {
            return Vec::new();
        }
        w.entities
            .values()
            .filter(|e| e.vivo && crate::regiao::eh_candidato(e))
            .filter_map(|e| {
                w.game
                    .inimigos
                    .iter()
                    .find(|d| {
                        d.entidade
                            .as_deref()
                            .is_some_and(|x| x.strip_prefix('/').unwrap_or(x) == e.id)
                            || d.tag.as_ref().is_some_and(|t| e.tags.contains(t))
                    })
                    .map(|d| (e.id.clone(), d.clone()))
            })
            .collect()
    }

    /// Ponto perto do inimigo com o cenário entre ele e o alvo.
    fn achar_cobertura(
        &self,
        w: &World<GameRules>,
        id: &str,
        eu: &Capsula,
        alvo: &str,
        c: &Capsula,
    ) -> Option<Vec3> {
        let mut melhor: Option<(f32, Vec3)> = None;
        let direcoes = if w.scene.dim == Dim::D2 { 2 } else { 12 };
        for raio in [2.0_f32, 4.0, 6.0] {
            for k in 0..direcoes {
                let ang = k as f32 / direcoes as f32 * std::f32::consts::TAU;
                let p = eu.pes + Vec3::new(ang.cos(), 0.0, ang.sin()) * raio;
                let peito = p + Vec3::Y * (eu.altura * 0.6);
                if self.linha_livre(w, c.olhos(), peito, alvo, id)
                    || !self.linha_livre(w, eu.centro(), peito, id, "")
                {
                    continue;
                }
                // não corre para cima do alvo
                let custo = raio + (4.0 - p.distance(c.pes)).max(0.0) * 3.0;
                if melhor.is_none_or(|m| custo < m.0) {
                    melhor = Some((custo, p));
                }
            }
        }
        melhor.map(|m| m.1)
    }

    /// Um passo do comportamento de todos os inimigos.
    pub(crate) fn processar_inimigos(&mut self, w: &mut World<GameRules>) {
        let lista = self.inimigos_vivos(w);
        self.jog
            .inimigos
            .retain(|id, _| lista.iter().any(|(i, _)| i == id));
        let agora = w.sim.time;
        for (k, (id, d)) in lista.iter().enumerate() {
            let Some(eu) = capsula(w, id, self.combatente(w, id)) else {
                continue;
            };
            let mut st = self
                .jog
                .inimigos
                .get(id)
                .cloned()
                .unwrap_or_else(|| EstadoInimigo {
                    posto: eu.pes,
                    desde: agora,
                    // espalha as percepções pelos passos
                    percebe_em: agora + PERCEPCAO_S * (k % 8) as f64 / 8.0,
                    ..EstadoInimigo::default()
                });
            self.fases_do_chefe(w, id, d, &mut st);
            if agora + 1e-9 >= st.percebe_em {
                st.percebe_em = agora + PERCEPCAO_S;
                self.perceber(w, id, d, &eu, &mut st);
            }
            // o som dura um passo: escuta sempre
            if matches!(st.modo, ModoInimigo::Patrulha | ModoInimigo::Voltar) {
                let alvos = self.alvos_de(w, d, id, eu.pes);
                if let Some((quem, pos)) = self.escuta(d, &eu, &alvos) {
                    st.alvo = quem;
                    st.visto = pos;
                    st.visto_em = agora;
                    self.mudar_modo(w, id, &mut st, ModoInimigo::Procurar);
                }
            }
            // quem apanha sabe de onde veio
            let ferido = self
                .jog
                .lutas
                .get(id)
                .filter(|l| l.ultimo_dano.is_some_and(|t| t > st.visto_em))
                .map(|l| l.ultimo_autor.clone())
                .filter(|a| !a.is_empty() && a != id);
            if let Some(a) = ferido
                && let Some(p) = w.entity_position(&a)
            {
                st.alvo = a;
                st.visto = p;
                st.visto_em = agora;
                if matches!(
                    st.modo,
                    ModoInimigo::Patrulha | ModoInimigo::Voltar | ModoInimigo::Procurar
                ) {
                    self.mudar_modo(w, id, &mut st, ModoInimigo::Perseguir);
                }
            }
            self.agir(w, id, d, &eu, &mut st);
            self.jog.inimigos.insert(id.clone(), st.clone());
            if st.modo == ModoInimigo::Perseguir && !st.avisou {
                if let Some(x) = self.jog.inimigos.get_mut(id) {
                    x.avisou = true;
                }
                let c = Ctx::de(format!("inimigo:{}", d.id))
                    .com_ator(Some(id.clone()))
                    .com_alvo(Some(st.alvo.clone()));
                self.executar(w, &d.ao_perceber, &c);
                if !d.grupo.is_empty() {
                    for (outro, od) in &lista {
                        let perto = w
                            .entity_position(outro)
                            .is_some_and(|p| p.distance(eu.pes) <= d.aviso);
                        if outro != id && od.grupo == d.grupo && perto {
                            self.alertar_um(w, outro, &st.alvo, st.visto, "grupo");
                        }
                    }
                }
            }
        }
    }

    fn fases_do_chefe(
        &mut self,
        w: &mut World<GameRules>,
        id: &str,
        d: &InimigoDef,
        st: &mut EstadoInimigo,
    ) {
        if st.fases >= d.fases.len() {
            return;
        }
        let Some(v) = self.combat_view(w, id) else {
            return;
        };
        let fracao = v.vida / v.vida_max.max(1e-6);
        while let Some(f) = d.fases.get(st.fases).filter(|f| fracao <= f.vida_abaixo) {
            st.fases += 1;
            w.emit(WorldEvent::new("enemy.phase", id, "").with("fase", st.fases as i64));
            if let Some(a) = &f.arma
                && let Err(e) = self.equipar(w, id, a, true)
            {
                self.erro(w, id, e.to_string());
            }
            let c = Ctx::de(format!("inimigo:{}", d.id))
                .com_ator(Some(id.to_string()))
                .com_alvo(Some(st.alvo.clone()));
            self.executar(w, &f.ao_entrar, &c);
        }
    }

    fn perceber(
        &mut self,
        w: &mut World<GameRules>,
        id: &str,
        d: &InimigoDef,
        eu: &Capsula,
        st: &mut EstadoInimigo,
    ) {
        let agora = w.sim.time;
        let atento = !matches!(st.modo, ModoInimigo::Patrulha | ModoInimigo::Voltar);
        let visto = self
            .alvos_de(w, d, id, eu.pes)
            .into_iter()
            .find(|(a, c)| self.enxerga(w, d, id, eu, a, c, atento));
        let Some((alvo, c)) = visto else {
            st.vendo_desde = None;
            st.vendo = false;
            return;
        };
        let desde = *st.vendo_desde.get_or_insert(agora);
        if !atento && agora - desde + 1e-9 < d.reacao_s as f64 {
            return;
        }
        st.vendo = true;
        st.alvo = alvo;
        st.visto = c.pes;
        st.visto_em = agora;
        if matches!(
            st.modo,
            ModoInimigo::Patrulha | ModoInimigo::Voltar | ModoInimigo::Procurar
        ) {
            self.mudar_modo(w, id, st, ModoInimigo::Perseguir);
            w.emit(WorldEvent::new("enemy.alert", id, &st.alvo).with("motivo", "visao"));
        }
    }

    fn agir(
        &mut self,
        w: &mut World<GameRules>,
        id: &str,
        d: &InimigoDef,
        eu: &Capsula,
        st: &mut EstadoInimigo,
    ) {
        let agora = w.sim.time;
        let no_modo = agora - st.desde;
        let fase = st.fases.checked_sub(1).and_then(|i| d.fases.get(i));
        let vel = d.velocidade * fase.map_or(1.0, |f| f.velocidade);
        let alvo = capsula(w, &st.alvo, self.combatente(w, &st.alvo)).filter(|_| {
            w.entity(&st.alvo).is_some_and(|e| e.vivo) && !self.em_respiro(w, &st.alvo)
        });
        let lutando = matches!(
            st.modo,
            ModoInimigo::Perseguir
                | ModoInimigo::Atacar
                | ModoInimigo::Cobertura
                | ModoInimigo::Recuar
        );
        if lutando {
            let longe = d.limite > 0.0 && plano(eu.pes - st.posto).length() > d.limite;
            if alvo.is_none() || longe {
                self.mudar_modo(w, id, st, ModoInimigo::Voltar);
            } else if agora - st.visto_em > d.memoria_s as f64 {
                self.mudar_modo(w, id, st, ModoInimigo::Procurar);
            }
        }
        if lutando
            && !st.recuou
            && d.recuar_abaixo > 0.0
            && self
                .combat_view(w, id)
                .is_some_and(|v| v.vida <= v.vida_max * d.recuar_abaixo)
        {
            st.recuou = true;
            self.mudar_modo(w, id, st, ModoInimigo::Recuar);
        }
        if d.foge && matches!(st.modo, ModoInimigo::Perseguir | ModoInimigo::Atacar) {
            self.mudar_modo(w, id, st, ModoInimigo::Recuar);
        }
        let arma = self.arma_de(w, id).cloned();
        let ataque = if d.distancia_ataque > 0.0 {
            d.distancia_ataque
        } else {
            arma.as_ref().map_or(1.5, |a| alcance_da_arma(w, &a.modo))
        };
        match (st.modo, alvo) {
            (ModoInimigo::Patrulha, _) => {
                let ponto = if d.patrulha.is_empty() {
                    st.posto
                } else {
                    d.patrulha[st.ponto % d.patrulha.len()]
                };
                // caminho impossível: tenta o próximo ponto em vez de ficar parado para sempre
                let preso = st.destino.is_some() && agora > st.ordem_em + 25.0;
                if preso && d.patrulha.len() > 1 {
                    st.ponto = (st.ponto + 1) % d.patrulha.len();
                    st.destino = None;
                } else if plano(ponto - eu.pes).length() > 0.6 {
                    if agora >= st.espera_ate {
                        self.ir(w, id, st, ponto, d.velocidade_patrulha, 0.3);
                        if let Some(v) = plano(ponto - eu.pes).try_normalize() {
                            self.jog.olhares.insert(id.to_string(), v);
                        }
                    }
                } else {
                    self.parar(w, id, st);
                    if d.patrulha.len() > 1 {
                        st.ponto = (st.ponto + 1) % d.patrulha.len();
                        st.espera_ate = agora + d.espera_s as f64;
                    }
                }
            }
            (ModoInimigo::Voltar, _) => {
                st.avisou = false;
                st.recuou = false;
                if plano(st.posto - eu.pes).length() > 0.8 && no_modo < 30.0 {
                    self.ir(w, id, st, st.posto, d.velocidade_patrulha.max(0.5), 0.4);
                } else {
                    self.parar(w, id, st);
                    self.mudar_modo(w, id, st, ModoInimigo::Patrulha);
                }
            }
            (ModoInimigo::Procurar, _) => {
                if plano(st.visto - eu.pes).length() > 1.0 && no_modo < d.memoria_s as f64 {
                    self.ir(w, id, st, st.visto, vel, 0.6);
                } else {
                    // olha em volta no lugar
                    self.parar(w, id, st);
                    let giro = glam::Quat::from_rotation_y(1.5 * w.sim.config.dt);
                    let olhar = giro * self.olhar_de(w, id);
                    self.jog.olhares.insert(id.to_string(), olhar);
                    if no_modo > d.memoria_s as f64 * 2.0 {
                        self.mudar_modo(w, id, st, ModoInimigo::Voltar);
                    }
                }
            }
            (ModoInimigo::Perseguir | ModoInimigo::Atacar, Some(c)) => {
                let falta = plano(c.pes - eu.pes);
                let dist = (falta.length() - eu.raio - c.raio).max(0.0);
                let livre = self.linha_livre(w, eu.olhos(), c.centro(), id, &st.alvo);
                if dist > ataque || !livre {
                    self.mudar_modo(w, id, st, ModoInimigo::Perseguir);
                    let destino = if livre || st.vendo { c.pes } else { st.visto };
                    // sem linha de tiro, chegar perto não basta: contorna o obstáculo
                    let perto = if livre { (ataque * 0.7).max(0.5) } else { 0.5 };
                    self.ir(w, id, st, destino, vel, perto);
                    return;
                }
                self.mudar_modo(w, id, st, ModoInimigo::Atacar);
                if d.distancia_minima > 0.0 && dist < d.distancia_minima {
                    let foge = eu.pes - falta.normalize_or(Vec3::X) * d.distancia_minima;
                    self.ir(w, id, st, foge, vel, 0.3);
                } else {
                    self.parar(w, id, st);
                }
                self.encarar(w, id, c.centro());
                if agora + 1e-9 < st.ataca_em {
                    return;
                }
                let pedido = PedidoAtaque {
                    alvo: st.alvo.clone(),
                    ..PedidoAtaque::default()
                };
                if self.atacar(w, id, &pedido, d.erro_graus) {
                    let intervalo = d.intervalo_s * fase.map_or(1.0, |f| f.intervalo);
                    let cadencia = arma.map_or(0.0, |a| a.cadencia_s);
                    st.ataca_em = agora + (intervalo + cadencia).max(0.0) as f64;
                    if d.cobertura
                        && let Some(p) = self.achar_cobertura(w, id, eu, &st.alvo, &c)
                    {
                        self.mudar_modo(w, id, st, ModoInimigo::Cobertura);
                        self.ir(w, id, st, p, vel, 0.2);
                    }
                }
            }
            (ModoInimigo::Cobertura, Some(_)) => {
                let recarregando = self.combat_view(w, id).is_some_and(|v| v.recarga.is_some());
                if no_modo > 1.5 && !recarregando {
                    self.mudar_modo(w, id, st, ModoInimigo::Perseguir);
                } else if let Some(p) = st.destino {
                    self.ir(w, id, st, p, vel, 0.2);
                }
            }
            (ModoInimigo::Recuar, Some(c)) => {
                let longe =
                    plano(c.pes - eu.pes).length() > d.visao * if d.foge { 1.4 } else { 1.0 };
                if d.foge && longe && no_modo > 2.0 {
                    self.mudar_modo(w, id, st, ModoInimigo::Voltar);
                } else if !d.foge && (no_modo > 5.0 || longe) {
                    self.mudar_modo(w, id, st, ModoInimigo::Perseguir);
                } else {
                    let fuga = plano(eu.pes - c.pes).normalize_or(Vec3::X) * 6.0;
                    // sem espaço para trás, foge para o posto
                    let destino = if self.linha_livre(w, eu.centro(), eu.centro() + fuga, id, "") {
                        eu.pes + fuga
                    } else {
                        st.posto
                    };
                    self.ir(w, id, st, destino, vel * 1.1, 0.5);
                }
            }
            // alvo sumiu: o começo do próximo passo volta ao posto
            _ => self.parar(w, id, st),
        }
    }
}
