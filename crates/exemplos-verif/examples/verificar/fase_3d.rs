//! Vale da Nascente (fase 3D), em três partidas, com o Bento e a Iara como personagens híbridos
//! (modelo com esqueleto e animação sobre uma cápsula):
//!
//! 1. **Começo**: roteiro de abertura (câmera fixa olhando a Iara → terceira pessoa), câmera da
//!    cabeça e a fixa olhando o Bento (ativadas pela API, como os gatilhos fazem), quanto o Bento anda
//!    pela navegação (`andar_ate`) e o save (gravar, carregar e comparar o hash do estado).
//! 2. **Vitória**: a rota inteira pelo roteiro de ações (navegação até cada ponto, `interagir`,
//!    escolhas do diálogo); depois da conversa a Iara recebe o `andar_ate` de seguir o Bento, como o
//!    script C# faz (os scripts ficam desligados na verificação). Confere objetivos, que a
//!    câmera não sai da terceira pessoa no vau nem perto do remanso, checkpoint, música, quanto a Iara ficou perto e o tempo.
//! 3. **Água**: o vau, o córrego e o remanso têm a profundidade prometida; parado no córrego com água pela
//!    cintura o Bento não se afoga; no remanso, sair logo não mata.
//! 4. **Derrota**: ficar no remanso fundo três vezes; cada morte só vem depois do aviso e de segundos com a
//!    cabeça debaixo d'água.

use super::{Checagem, checa, etapa};
use exemplos_verif::sessao::Sessao;
use glam::{Vec2, Vec3};
use std::path::Path;
use world::{EntityKind, Value};

const J: &str = "bento";

fn p(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

fn interagir(s: &mut Sessao) -> Option<String> {
    let r = s.interagir(J);
    println!("    · interagiu: {r:?}");
    if r.is_none() {
        for v in s.engine.interactions_for(J) {
            println!(
                "      interação {} → {} a {:.2} m, disponível {}, {:?}",
                v.id, v.alvo, v.distancia, v.disponivel, v.motivo
            );
        }
    }
    s.passos(5);
    r
}

fn cameras(s: &Sessao) -> Vec<String> {
    s.eventos("camera.switch")
        .filter_map(|e| e.dados.get("camera").map(|v| v.to_string()))
        .collect()
}

/// Altura do Bento na cena, m.
const ALTURA: f64 = 1.75;

/// Anda reto com a ação do controle, sem parar no fim: em água funda, parar é boiar.
fn rumo(s: &mut Sessao, x: f32, z: f32, segundos: f64) -> f32 {
    let _ = s.andar_ate(J, p(x, 1.0, z), 0.3, segundos);
    s.pos(J)
        .map_or(f32::NAN, |q| Vec2::new(q.x - x, q.z - z).length())
}

/// Profundidades e o que a água faz com quem está nela.
fn agua(pasta: &Path, c: &mut Vec<Checagem>) -> anyhow::Result<()> {
    etapa("partida 3: vau, córrego e remanso");
    let mut s = Sessao::abrir(pasta, None)?;
    s.imprimir = false;
    s.ate_evento("script.end", 15.0);
    let vau = s.num("water_depth('vau')");
    let corrego = s.num("water_depth('corrego_travessia')");
    let remanso = s.num("water_depth('remanso_fundo')");
    c.push(checa(
        (0.1..0.45 * ALTURA).contains(&vau)
            && (0.45 * ALTURA..0.75 * ALTURA).contains(&corrego)
            && remanso > ALTURA,
        format!(
            "profundidades: vau {vau:.2} m, córrego {corrego:.2} m (cintura), remanso {remanso:.2} m (o Bento tem {ALTURA} m)"
        ),
    ));
    // vai pelo vau e sobe o córrego por dentro
    rumo(&mut s, 0.0, 1.1, 12.0);
    let falta = rumo(&mut s, 1.7, 7.0, 8.0);
    let molhado = s.engine.world().submerso(J).unwrap_or(0.0);
    let mut cabeca = 0.0f64;
    for _ in 0..15 {
        s.rodar(1.0);
        cabeca = cabeca.max(s.num("particles_in('agua', 'cabeca')"));
    }
    c.push(checa(
        falta < 1.0 && molhado > 0.3 && s.num("deaths()") < 0.5 && s.num("var('vida')") > 99.0,
        format!(
            "15 s parado no córrego, com água em {:.0}% da altura: não se afoga (água na cabeça: no máximo {cabeca:.0} partículas; mortes {})",
            molhado * 100.0,
            s.valor("deaths()")
        ),
    ));
    // entra no remanso e sai logo
    rumo(&mut s, -0.2, 1.1, 10.0);
    rumo(&mut s, -6.0, -2.5, 12.0);
    rumo(&mut s, -3.4, -6.4, 6.0);
    let dentro = s.cond("inside('bento', 'remanso_fundo')");
    // nadando ele oscila: vale qualquer instante do primeiro segundo e meio
    let mut nada = false;
    for _ in 0..90 {
        s.passo();
        nada |= s.engine.world().nadando(J).unwrap_or(false);
    }
    rumo(&mut s, -8.5, -4.0, 10.0);
    s.rodar(8.0);
    c.push(checa(
        dentro && nada && s.num("deaths()") < 0.5,
        format!("nadou no remanso (dentro: {dentro}, nadando: {nada}) e saiu a tempo, vivo"),
    ));
    Ok(())
}

/// Roteiro de verificação.
pub fn rodar(pasta: &Path) -> anyhow::Result<Vec<Checagem>> {
    let mut c = Vec::new();

    // `FASE3D_SO_DERROTA=1` pula as partidas 1 e 2 (depuração da água e da derrota)
    if std::env::var("FASE3D_SO_DERROTA").is_err() {
        // ------------------------------------------------------------------ 1. começo
        etapa("partida 1: começo, câmeras e save");
        let mut s = Sessao::abrir(pasta, None)?;
        s.imprimir = false;
        {
            let w = s.engine.world();
            println!(
                "    mundo: {} partículas, {} entidades, {} colisores",
                w.sim.particles.alive_count(),
                w.entities.len(),
                w.sim.colliders.len()
            );
        }
        let hibrido = {
            let w = s.engine.world();
            ["bento", "iara"].iter().all(|id| {
                matches!(w.defs.get(*id).map(|d| &d.kind),
                    Some(EntityKind::Modelo(m)) if m.personagem.is_some() && m.animacao.is_some())
            })
        };
        c.push(checa(
            hibrido,
            "o Bento e a Iara são personagens híbridos com animação",
        ));
        let abertura = s.ate_evento("script.end", 15.0);
        c.push(checa(
            abertura
                && cameras(&s).iter().any(|c| c.contains("cam_iara"))
                && cameras(&s).iter().any(|c| c.contains("cam_3p")),
            format!(
                "roteiro de abertura (falas com áudio, animação, câmera fixa olhando a Iara → terceira pessoa): terminou em t={:.1} s; câmeras {:?}",
                s.tempo(),
                cameras(&s)
            ),
        ));
        let alvo = p(-9.0, 1.0, -3.0);
        let p0 = s.pos(J).unwrap_or(Vec3::NAN);
        let t_nav = s.tempo();
        let chegou = s.navegar_ate(J, alvo, 0.6, 15.0)?;
        let p1 = s.pos(J).unwrap_or(Vec3::NAN);
        let andou = Vec2::new(p1.x - p0.x, p1.z - p0.z).length();
        let falta0 = Vec2::new(alvo.x - p0.x, alvo.z - p0.z).length();
        let falta1 = Vec2::new(alvo.x - p1.x, alvo.z - p1.z).length();
        c.push(checa(
            chegou,
            format!(
                "o Bento anda pela navegação até um ponto a {falta0:.1} m: andou {andou:.2} m e ficou a {falta1:.1} m do destino — {} em {:.1} s",
                if chegou { "chegou" } else { "NÃO chegou" },
                s.tempo() - t_nav
            ),
        ));
        // Câmeras pela API: nenhum gatilho da fase as usa.
        let cab = s.engine.set_active_camera("cam_cabeca", 0.8).is_ok();
        s.passos(30);
        let fixa = s.engine.set_active_camera("cam_remanso", 1.0).is_ok();
        s.passos(30);
        c.push(checa(
            cab && fixa,
            format!(
                "câmera da cabeça do Bento e câmera fixa olhando o Bento ativadas na mesma cena (ativa agora: {:?})",
                s.engine.world().scene.camera_ativa
            ),
        ));
        // Save: gravar, mudar o mundo, carregar e comparar o hash.
        let hash_save = s.engine.state_hash();
        let save = s
            .engine
            .save_snapshot("save_1")
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        s.rodar(2.0);
        let hash_depois = s.engine.state_hash();
        s.engine
            .load_snapshot("save_1")
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        let hash_carregado = s.engine.state_hash();
        c.push(checa(
            hash_carregado == hash_save && hash_depois != hash_save,
            format!(
                "save: gravado em {} ({} bytes); 2 s depois o hash mudou ({hash_depois:016x}); carregado, voltou a {hash_carregado:016x}, igual ao gravado",
                save.caminho.display(),
                save.tamanho
            ),
        ));
        println!("    vazão: {:.0} passos/s ({} passos)", s.vazao(), s.passos);
        drop(s);

        // ------------------------------------------------------------------ 2. vitória
        etapa("partida 2: até a vitória pela navegação");
        let mut s = Sessao::abrir(pasta, None)?;
        s.imprimir = false;
        s.ate_evento("script.end", 15.0);
        let t0 = s.tempo();
        let mut trechos: Vec<String> = Vec::new();
        let mut iara_max = 0.0f32;
        // anda pela navegação até o ponto; registra o trecho e a distância da Iara
        let mut ir = |s: &mut Sessao,
                      nome: &str,
                      x: f32,
                      z: f32,
                      iara_max: &mut f32,
                      seguindo: bool|
         -> anyhow::Result<bool> {
            let a = s.pos(J).unwrap_or(Vec3::NAN);
            let ti = s.tempo();
            let destino = p(x, a.y, z);
            let chegou = s.navegar_ate(J, destino, 0.45, 40.0)?;
            let b = s.pos(J).unwrap_or(Vec3::NAN);
            let falta = Vec2::new(x - b.x, z - b.z).length();
            let iara = s
                .pos("iara")
                .map_or(f32::NAN, |q| Vec2::new(q.x - b.x, q.z - b.z).length());
            if seguindo && iara.is_finite() {
                *iara_max = iara_max.max(iara);
            }
            let texto = format!(
                "{nome}: {:.1} m em {:.1} s, {} (falta {falta:.2} m); Iara a {iara:.1} m, em {:.1?}",
                Vec2::new(b.x - a.x, b.z - a.z).length(),
                s.tempo() - ti,
                if chegou { "chegou" } else { "NÃO chegou" },
                s.pos("iara").map(|q| (q.x, q.y, q.z))
            );
            println!("    · {texto}");
            trechos.push(texto);
            Ok(chegou)
        };
        let mut rota_ok = true;
        rota_ok &= ir(&mut s, "até a Iara", -11.2, 1.4, &mut iara_max, false)?;
        interagir(&mut s);
        let falas = s.conduzir_dialogo(&[1], 40.0);
        for f in &falas {
            println!("    fala: {f}");
        }
        c.push(checa(
            s.concluido("conversar"),
            format!("diálogo com a Iara com escolha ({} falas)", falas.len()),
        ));
        // como o script IaraAcompanha.cs: a Iara segue o Bento pela navegação
        {
            let mut params = world::ValueMap::new();
            params.insert("alvo".into(), Value::Text(J.into()));
            params.insert("seguir".into(), Value::Bool(true));
            params.insert("distancia".into(), Value::Float(2.5));
            params.insert("max_distancia".into(), Value::Float(4.5));
            params.insert("perfil".into(), Value::Text("humano".into()));
            s.engine
                .send_action(api::ActionInput {
                    entidade: "iara".into(),
                    acao: "andar_ate".into(),
                    valor: 1.0,
                    eixo: Vec2::ZERO,
                    params,
                })
                .map_err(|e| anyhow::anyhow!("{e}"))?;
        }
        let iara_seguindo = true;
        rota_ok &= ir(
            &mut s,
            "semente 1",
            -8.0,
            -4.0,
            &mut iara_max,
            iara_seguindo,
        )?;
        interagir(&mut s);
        rota_ok &= ir(
            &mut s,
            "travessia do córrego",
            5.0,
            1.0,
            &mut iara_max,
            iara_seguindo,
        )?;
        s.passos(20);
        c.push(checa(
            s.n("checkpoint") >= 1,
            "atravessou o córrego e gravou o checkpoint da margem leste",
        ));
        rota_ok &= ir(&mut s, "semente 2", 6.0, 4.5, &mut iara_max, iara_seguindo)?;
        interagir(&mut s);
        rota_ok &= ir(&mut s, "semente 3", 6.5, -4.0, &mut iara_max, iara_seguindo)?;
        interagir(&mut s);
        c.push(checa(
            s.concluido("sementes"),
            format!("juntou as três sementes ({})", s.valor("var('sementes')")),
        ));
        // volta pelo vau e passa pela beira do remanso
        rota_ok &= ir(
            &mut s,
            "vau, na volta",
            4.6,
            1.1,
            &mut iara_max,
            iara_seguindo,
        )?;
        rota_ok &= ir(
            &mut s,
            "beira do remanso",
            -6.5,
            -3.6,
            &mut iara_max,
            iara_seguindo,
        )?;
        rota_ok &= ir(
            &mut s,
            "canteiro",
            -12.0,
            -2.0,
            &mut iara_max,
            iara_seguindo,
        )?;
        interagir(&mut s);
        let venceu = s.ate_evento("game.won", 8.0) || s.resultado().starts_with("won");
        s.rodar(4.0);
        let t_rota = s.tempo() - t0;
        println!("    objetivos: {}", s.objetivos());
        let quedas_bento = s.eventos("body.fell").filter(|e| e.origem == J).count();
        let quedas_iara = s
            .eventos("body.fell")
            .filter(|e| e.origem == "iara")
            .count();
        let falhas_nav = s.eventos("nav.failed").count();
        let iara_fim = match (s.pos(J), s.pos("iara")) {
            (Some(a), Some(b)) => Vec2::new(a.x - b.x, a.z - b.z).length(),
            _ => f32::NAN,
        };
        let controles = (
            s.engine
                .inspect_body(J)
                .map(|i| i.controle)
                .unwrap_or_default(),
            s.engine
                .inspect_body("iara")
                .map(|i| i.controle)
                .unwrap_or_default(),
        );
        c.push(checa(
            rota_ok,
            format!(
                "o Bento (corpo, {}) percorreu a rota inteira pela navegação: {}",
                controles.0,
                trechos.join("; ")
            ),
        ));
        c.push(checa(
            venceu && s.resultado().starts_with("won") && s.num("deaths()") < 0.5,
            format!(
                "VITÓRIA com o Bento como corpo: {} em {t_rota:.0} s de jogo — objetivos {}",
                s.resultado(),
                s.objetivos()
            ),
        ));
        c.push(checa(
            iara_seguindo && iara_max.is_finite() && iara_max < 9.0 && iara_fim < 6.0,
            format!(
                "a Iara (corpo, controle agora {}) seguiu o Bento: ficou no máximo a {iara_max:.1} m dele ao fim de cada trecho e terminou a {iara_fim:.1} m",
                controles.1
            ),
        ));
        c.push(checa(
            quedas_bento == 0 && quedas_iara == 0,
            format!(
                "quedas: Bento {quedas_bento}, Iara {quedas_iara}; falhas de navegação {falhas_nav}"
            ),
        ));
        let cams = cameras(&s);
        let tem = |id: &str| cams.iter().any(|c| c.contains(id));
        c.push(checa(
            !tem("cam_cabeca") && !tem("cam_remanso") && tem("cam_3p") && tem("cam_iara"),
            format!(
                "a câmera só muda na abertura e no final com a Iara; no córrego e no remanso fica em terceira pessoa: {}",
                cams.join(" → ")
            ),
        ));
        let com_audio = s
            .eventos("dialog.line")
            .filter(|e| e.dados.contains_key("audio"))
            .count();
        c.push(checa(
            com_audio >= 4,
            format!(
                "falas: {} linhas, {com_audio} com áudio sintetizado",
                s.n("dialog.line")
            ),
        ));
        let musicas: Vec<String> = s
            .eventos("music.state")
            .filter_map(|e| e.dados.get("estado").map(|v| v.to_string()))
            .collect();
        c.push(checa(
            musicas.iter().any(|m| m.contains("perigo"))
                && musicas.iter().any(|m| m.contains("vitoria")),
            format!("música por regra: {}", musicas.join(" → ")),
        ));
        println!("    eventos de jogo: {}", s.resumo_eventos());
        println!(
            "    vazão: {:.0} passos/s ({} passos, {:.1} ms por passo)",
            s.vazao(),
            s.passos,
            1e3 * s.parede_s / s.passos.max(1) as f64
        );
        drop(s);
    }
    // ------------------------------------------------------------------ 3. água
    agua(pasta, &mut c)?;
    // ------------------------------------------------------------------ 4. derrota
    etapa("partida 4: derrota (três vezes no remanso fundo)");
    let mut s = Sessao::abrir(pasta, None)?;
    s.imprimir = false;
    s.ate_evento("script.end", 15.0);
    for i in 1..=3 {
        rumo(&mut s, -3.0, -7.5, 20.0);
        let avisou = s.ate("var('sem_ar') == 1", 20.0);
        let t = s.tempo();
        let grave = s.ate("var('sem_ar') == 2", 10.0);
        let morreu = s.ate(&format!("deaths() >= {i}"), 10.0);
        let sem_ar = s.tempo() - t;
        println!(
            "    tentativa {i}: avisou {avisou}, morreu {morreu} {sem_ar:.1} s depois, mortes {}, resultado {}",
            s.valor("deaths()"),
            s.resultado()
        );
        c.push(checa(
            avisou && grave && morreu && sem_ar > 6.5,
            format!("afogamento {i}: {sem_ar:.1} s com a cabeça debaixo d'água, com dois avisos"),
        ));
        if i < 3 {
            s.ate_evento("respawn", 6.0);
            s.passos(10);
        }
    }
    s.rodar(2.0);
    c.push(checa(
        s.resultado().starts_with("lost"),
        format!(
            "DERROTA: {} (motivo: {})",
            s.resultado(),
            s.valor("var('motivo_derrota')")
        ),
    ));
    Ok(c)
}
