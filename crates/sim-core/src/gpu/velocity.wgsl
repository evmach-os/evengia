// Fase de velocidades (solver/contact.rs::update_velocities): v = (x - prev) / h, restituição
// (contatos e colisores), XSPH, limite, registros de impacto/respingo e dano por impacto.

// velocidade nova `(x - prev) / h` (calculada na hora, sem passada extra)
// (quem não se move neste subpasso fica com a velocidade que tem; fixas e dormindo têm zero)
fn vnew(i: u32) -> vec3<f32> {
    if (wa(i) > 0.0) {
        return (pos[i].xyz - prev[i].xyz) / h_de(kindb[i]);
    }
    return vel[i].xyz;
}

// altura da coluna que a pressão de uma partícula de líquido sustenta
fn coluna(i: u32, h: f32, g: f32) -> f32 {
    return -pbf_lambda[i] * wa(i) / (h * h * g);
}

// maior velocidade com que quem vem a `a` pode sair da batida com quem vem a `b` (contact.rs)
fn teto_da_batida(a: vec3<f32>, b: vec3<f32>, s: f32) -> f32 {
    let la = length(a);
    let lb = length(b);
    return select(max(la, lb), (s - 1.0) * la + s * lb, s > 1.0);
}

@compute @workgroup_size(WG)
fn k_vel_gather(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    if (!is_live()) { return; }
    let i = lin_id(gid, nwg);
    if (i >= P.n) { return; }
    let ki = kindb[i];
    let wi = wa(i);
    if (wi <= 0.0) {
        delta[i] = vec4<f32>(vnew(i), 0.0);
        return;
    }
    let h = h_de(ki);
    // apoios, e se algum deles leva a partícula junto (cinemática ou colisor em movimento)
    var apoios = 0u;
    var levada = false;
    var carga = 0.0;
    let xi = pos[i].xyz;
    let ri = pd[i].radius;
    let mi = mat_of(pd[i].material);
    let vi_old = vel[i].xyz;
    let vi = vnew(i);
    let thr = 2.0 * length(P.gravity.xyz) * h + 1e-4;
    var dv_c = vec3<f32>(0.0);
    // o grão não sai mais depressa do que a maior das batidas o lançaria (contact.rs)
    let grao = (ki & K_GRANULAR) != 0u;
    var teto_grao = max(length(vi_old), GRAIN_SLACK);
    var no_monte = true;
    let solta = select(DEPENETRATION_SPEED, GRAIN_SLACK, grao);
    var xsph = vec3<f32>(0.0);
    var imp = 0.0;
    var imp_other = 0u;
    var spl = 0.0;
    var spl_mat = 0u;
    let liquid_i = (ki & K_LIQUID) != 0u;
    var s_i = 1.0;
    // pasta (contact.rs): limite de escoamento e adesão
    var escoamento = 0.0;
    if (liquid_i) {
        s_i = fluid_rest(ri);
        escoamento = rheo_yield_at(mi, pd[i].moisture);
    }
    let g = max(length(P.gravity.xyz), 1.0);
    var v_volta = vi_old;
    var h_volta = 0.0;
    var w_volta = 1.0;
    if (escoamento > 0.0) { h_volta = coluna(i, h, g); }
    // coluna de água em volta (contact.rs)
    var col_filme = coluna(i, h, g);
    var peso_filme = 1.0;
    var dv_adesao = vec3<f32>(0.0);
    var dv_camada = vec3<f32>(0.0);
    var segura = 0.0;
    var no_solido = false;
    // quem foi posto no lugar confere se está dentro de outro corpo
    let marcas = pd[i].flags;
    let confere = (marcas & F_POSTA) == F_POSTA || (marcas & F_ENTRE) != 0u;
    var entre = false;
    // peça que se soltou de um corpo e ainda está dentro das outras dele (contact.rs)
    let marcada = (marcas & F_ENTRE) != 0u;
    var na_peca = false;
    let ni = ccount[i];
    if ((ki & K_GRID) != 0u) {
        let base = neighbors_start(i);
        let c0 = nbr_count[i];
        let cnt = c0 + atomicLoad(&ext[i].n);
        let eo = ext[i].off - c0;
        for (var q = 0u; q < cnt; q = q + 1u) {
            let j = vizinha(base, c0, eo, q);
            let kj = kindb[j];
            let rj = pd[j].radius;
            let d = xi - pos[j].xyz;
            let dist2 = dot(d, d);
            if (liquid_i && (kj & K_LIQUID) != 0u) {
                let hk = pair_kernel(ri, rj);
                if (dist2 < hk * hk) {
                    let peso = poly6(dist2, hk) / s_i;
                    xsph = xsph + (vnew(j) - vi) * peso;
                    col_filme = col_filme + coluna(j, h, g) * peso;
                    peso_filme = peso_filme + peso;
                    if (escoamento > 0.0) {
                        // Bingham entre camadas (contact.rs)
                        let rs = ri + rj;
                        if (dist2 < rs * rs * INTERACTION_FACTOR * INTERACTION_FACTOR) {
                            let tau = 0.5 * (escoamento + rheo_yield_at(mat_of(pd[j].material), pd[j].moisture));
                            let u = vnew(j) - vi;
                            let ul = length(u);
                            let teto = tau * 0.25 * rs * rs * h * wi;
                            let quer = ul * YIELD_SHARE * 2.0 * wi / (wi + wa(j));
                            if (ul > 1e-9) { dv_camada = dv_camada + u * (min(quer, teto) / ul); }
                        }
                        v_volta = v_volta + vel[j].xyz * peso;
                        h_volta = h_volta + coluna(j, h, g) * peso;
                        w_volta = w_volta + peso;
                    }
                }
                continue;
            }
            if (pair_kind(ki, kj, pd[i].body, pd[j].body) != PAIR_CONTACT) { continue; }
            let rsum = ri + rj;
            if (liquid_i != ((kj & K_LIQUID) != 0u)) {
                // adesão: impulso igual dos dois lados, até o que a área de contato segura
                var l = j;
                var sol = i;
                if (liquid_i) { l = i; sol = j; }
                let rl = pd[l].radius;
                let ml = mat_of(pd[l].material);
                let tau = ml.adhesion * mat_of(pd[sol].material).wettability;
                let alc = rsum + ADHESION_RANGE * rl;
                if (tau > 0.0 && dist2 < alc * alc && dist2 > 0.0) {
                    let n = d / sqrt(dist2);
                    let rel = vi - vnew(j);
                    let vn = dot(rel, n);
                    let u = rel - n * min(vn, 0.0);
                    let ul = length(u);
                    let teto = tau * h / (2.0 * rl * ml.density) / max(pd[l].inv_mass, 1e-12) * wi;
                    let quer = ul * pair_share(wi, wa(j), ni, ccount[j]);
                    if (ul > 1e-9) { dv_adesao = dv_adesao - u * (min(quer, teto) / ul); }
                    if (liquid_i) { no_solido = true; }
                }
            }
            let lim = rsum * (1.0 + CONTACT_SLOP);
            if (dist2 >= lim * lim) { continue; }
            let dist = sqrt(dist2);
            var n = fallback_normal(i, j);
            if (dist > 1e-6 * rsum) { n = d / dist; }
            if (confere && entre_corpos(i, j, ki, kj) && ja_sobrepostos(i, j)) { entre = true; }
            if (marcada && do_mesmo_corpo(i, j, ki, kj) && !mesmo_grupo(i, j)) {
                entre = entre || ja_sobrepostos(i, j);
                na_peca = na_peca || sobrepostos(i, j, PECA_DENTRO);
            }
            if (grao) {
                let e = 0.5 * (mi.restitution + mat_of(pd[j].material).restitution);
                let s = (1.0 + e) * wi / (wi + wa(j));
                teto_grao = max(teto_grao, teto_da_batida(vi_old, vel[j].xyz, s));
                if ((kj & K_GRANULAR) == 0u) { no_monte = false; }
            }
            apoios = apoios + 1u;
            if ((kj & K_KINEMATIC) != 0u && dot(vel[j].xyz, vel[j].xyz) > 1e-8) { levada = true; }
            let wj = wa(j);
            let wsum = wi + wj;
            // velocidade que este contato desfaz por subpasso: a carga do grão
            carga = carga + max(rsum - dist, 0.0) * pair_share(wi, wj, ni, ccount[j]) / h;
            let vrel_pre = dot(vi_old - vel[j].xyz, n);
            let vrel_new = dot(vi - vnew(j), n);
            // desfazer uma sobreposição move, mas não lança (solver/contact.rs)
            let teto = max(vrel_pre, solta);
            if (vrel_pre >= -thr) {
                if (vrel_new > teto) {
                    dv_c = dv_c - n * ((vrel_new - teto) * pair_share(wi, wj, ni, ccount[j]));
                }
                continue;
            }
            // água que dorme: só responde no passo seguinte (solver/contact.rs)
            if ((kj & (K_LIQUID | K_SLEEP)) == (K_LIQUID | K_SLEEP) && -vrel_pre > P.ambient.w) { continue; }
            let mj = mat_of(pd[j].material);
            let e = 0.5 * (mi.restitution + mj.restitution);
            let tgt = -e * vrel_pre;
            // desfazer a sobreposição da batida também não lança a gota nem o grão (solver/contact.rs)
            let agua = select(1e9, DEPENETRATION_SPEED, liquid_i != ((kj & K_LIQUID) != 0u));
            let teto_b = max(tgt, select(agua, GRAIN_SLACK, ((ki | kj) & K_GRANULAR) != 0u));
            dv_c = dv_c + n * ((clamp(vrel_new, tgt, teto_b) - vrel_new) * pair_share(wi, wj, ni, ccount[j]));
            if (oid[i] < oid[j] || wj <= 0.0) {
                let im = -vrel_pre * (1.0 + e) / wsum;
                if (im > imp) {
                    imp = im;
                    imp_other = pd[j].material + 1u;
                }
            }
            let liquid_j = (kj & K_LIQUID) != 0u;
            if ((liquid_i || liquid_j) && -vrel_pre > SPLASH_SPEED && -vrel_pre > spl) {
                spl = -vrel_pre;
                if (liquid_i) {
                    spl_mat = pd[i].material + 1u;
                } else {
                    spl_mat = pd[j].material + 1u;
                }
            }
        }
    }
    var dv = dv_c;
    if (liquid_i) {
        // coeficiente por SHAPE_REF_DT convertido para o subpasso (ver contact.rs)
        let cx = XSPH_BASE + clamp(rheo_at(mi, pd[i].moisture).y, 0.0, 1.0) * XSPH_VISCOSITY;
        dv = dv + xsph * (1.0 - pow(1.0 - cx, h / SHAPE_REF_DT));
    }
    dv = dv + dv_adesao + dv_camada;
    var saiu = vec3<f32>(0.0);
    var do_outro = 0.0;
    let de_grupo = group_of[i] != NONE_U;
    let saindo = pd[i].flags >> F_SAINDO;
    var dentro = 0.0;
    // maior velocidade dos pés que tocam este líquido (negativa: nenhum toca)
    var toque = -1.0;
    if ((ki & K_GRID) != 0u) {
        let alc = ri * (1.0 + CONTACT_SLOP);
        for (var k = 0u; k < P.n_colliders + P.extra.x; k = k + 1u) {
            let movel = k >= P.n_colliders;
            var c = cols[k];
            if (c.sala != pd[i].sala) { continue; }
            var vs = vec3<f32>(0.0);
            let t1 = ctrl.t + h;
            if (movel) {
                vs = col_velocidade(c, xi, t1);
                c = col_em(c, t1);
            } else if (col_longe(c, xi, xi, ri * (1.0 + ADHESION_RANGE))) {
                continue;
            }
            let s = collider_sdf(c, xi);
            let n = s.yzw;
            if (liquid_i && s.x < ri * (1.0 + ADHESION_RANGE)) {
                no_solido = true;
                var tau = max(mi.adhesion * mat_of(c.material).wettability, escoamento);
                if (escoamento <= 0.0) {
                    // atrito da água rasa no chão que ela molha (contact.rs)
                    let raso = clamp((1.0 - density[i]) / LIQUID_SURFACE_DENSITY, 0.0, 1.0);
                    let u = length(vi - vs);
                    let apoio = max(-dot(n, P.gravity.xyz) / max(length(P.gravity.xyz), 1e-6), 0.0);
                    let fina = 2.0 * ri / (2.0 * ri + col_filme / peso_filme);
                    let viscoso = FILM_FRICTION * 2.0 * ri * fina * fina;
                    tau = tau + mi.density * apoio * u * (FILM_DRAG * raso * u + viscoso);
                }
                if (tau > 0.0) {
                    let rel = vi + dv - vs;
                    let u = rel - n * min(dot(rel, n), 0.0);
                    let ul = length(u);
                    let teto = tau * h / (2.0 * ri * mi.density);
                    if (ul > 1e-9) {
                        dv = dv - u * (min(teto, ul) / ul);
                        segura = max(segura, teto);
                    }
                }
            }
            if (s.x >= alc) { continue; }
            if (grao) {
                let e = 0.5 * (mi.restitution + mat_of(c.material).restitution);
                teto_grao = max(teto_grao, teto_da_batida(vi_old, vs, 1.0 + e));
            }
            apoios = apoios + 1u;
            if (liquid_i && c.pe != 0u) { toque = max(toque, length(vs)); }
            if (dot(vs, vs) > 1e-8) { levada = true; }
            // só conta quem foi posto dentro de um colisor parado, ou quem o colisor que anda empurra (contact.rs)
            let sai = (ki & (K_LIQUID | K_GRANULAR)) == 0u && select(saindo != 0u, dot(vs, vs) > 1e-8, movel);
            if (sai) {
                var de = prev[i].xyz;
                var parte = min(DEPENETRATION_RATE * h, 1.0);
                if (movel) {
                    let c0 = cols[k];
                    de = c0.centro.xyz + c0.vel.xyz * t1
                        + quat_rotate(giro(c0.ang.xyz, h), de - (c0.centro.xyz + c0.vel.xyz * ctrl.t));
                    parte = 1.0;
                }
                let s0 = collider_sdf(c, de);
                // dois colisores lado a lado não contam a mesma saída duas vezes
                let mais = max(ri - s0.x, 0.0) * parte / h - dot(saiu, s0.yzw);
                if (!movel) { dentro = max(dentro, ri - s0.x); }
                if (mais > 0.0) {
                    saiu = saiu + s0.yzw * mais;
                    do_outro = max(do_outro, dot(vs, s0.yzw));
                }
            }
            let vn_pre = dot(vi_old - vs, n);
            let vn_new = dot(vi + dv - vs, n);
            if (vn_pre >= -thr) {
                let teto = max(vn_pre, select(0.0, solta, (ki & (K_LIQUID | K_GRANULAR)) != 0u || movel));
                if (vn_new > teto && !(de_grupo && sai)) { dv = dv - n * (vn_new - teto); }
                continue;
            }
            let e = 0.5 * (mi.restitution + mat_of(c.material).restitution);
            let tgt = -e * vn_pre;
            if (vn_new < tgt) {
                let salto = n * (tgt - vn_new);
                dv = dv + salto;
                if (movel && !liquid_i) {
                    acumular(k - P.n_colliders, cols[k], t1, xi, salto * (-1.0 / wi), 0u);
                }
            } else if (grao || (liquid_i && movel)) {
                dv = dv - n * max(vn_new - max(tgt, solta), 0.0);
            }
            let im = -vn_pre * (1.0 + e) / wi;
            if (im > imp) {
                imp = im;
                imp_other = c.material + 1u;
            }
            if (liquid_i && -vn_pre > SPLASH_SPEED && -vn_pre > spl) {
                spl = -vn_pre;
                spl_mat = pd[i].material + 1u;
            }
        }
    }
    var v = vi + dv;
    if (grao && apoios > 0u) {
        let baixo = P.gravity.xyz / max(length(P.gravity.xyz), 1e-9);
        if (no_monte && any(baixo != vec3<f32>(0.0))) {
            let u = length(v);
            let lim = teto_grao + max(dot(P.gravity.xyz, v), 0.0) * h / max(u, 1e-9);
            if (u > lim) { v = v * (lim / u); }
        } else {
            v = v + baixo * max(-dot(v, baixo) - teto_grao, 0.0);
        }
    }
    if (!de_grupo) {
        v = v - devolver(v, vi_old, saiu, do_outro);
        saiu = vec3<f32>(0.0);
    }
    goal[i] = vec4<f32>(saiu, do_outro);
    let vagar = 2.0 * P.fluid.w;
    if (liquid_i && length(v) < vagar && any(P.gravity.xyz != vec3<f32>(0.0))) {
        // líquido quase parado: perde o resto da agitação (contact.rs)
        let k = 1.0 - pow(1.0 - LIQUID_REST_DAMPING, h / SHAPE_REF_DT);
        v = v * (1.0 - k * (1.0 - length(v) / vagar));
    }
    if (escoamento > 0.0) {
        // Bingham: abaixo do limite de escoamento a camada não muda de velocidade (contact.rs)
        let col = h_volta / w_volta;
        var apoio = 1.0;
        if (!no_solido) { apoio = clamp(col / (YIELD_SUPPORT * ri), 0.0, 1.0); }
        let teto = apoio * escoamento * h / (mi.density * (2.0 * ri + col));
        // (a predição já somou a gravidade às velocidades: a referência é antes dela)
        let u = v - (v_volta / w_volta - P.gravity.xyz * h);
        let ul = length(u);
        if (ul > 1e-9) { v = v - u * (min(teto, ul) / ul); }
        segura = max(segura, teto);
    }
    if (toque >= 0.0) {
        // o pé dá ao líquido no máximo a própria velocidade (contact.rs)
        let lim = max(length(vi_old), toque) + length(P.gravity.xyz) * h;
        let u = length(v);
        if (u > lim) { v = v * (lim / u); }
    }
    let sp = length(v);
    if (sp > P.gravity.w) {
        v = v * (P.gravity.w / sp);
    }
    if (P.dim2 != 0u) { v.z = 0.0; }
    // sólido apoiado e quase parado volta para onde estava (o atrito de uma passada deixa um resto)
    let mu_i = particle_mu(mi, pd[i].moisture);
    // (a carga só conta para grãos: num corpo, travar partículas uma a uma briga com as restrições)
    if ((pd[i].solta & 1u) == 0u) { carga = 0.0; }
    let parada = (ki & (K_LIQUID | K_GAS)) == 0u && apoios > 0u && !levada
        && length(v) < REST_FACTOR * mu_i * max(length(P.gravity.xyz) * h, 0.5 * carga);
    // (já parada: é com ela assim que a média do corpo conta, k_vel_grupo)
    delta[i] = vec4<f32>(select(v, vec3<f32>(0.0), parada), select(select(0.0, 2.0, segura > 0.0), 1.0, parada));
    // a marca de quem foi posto no lugar acaba quando ele sai, ou em 1 s
    if (saindo != 0u) {
        var falta = 0u;
        // (num corpo rígido ela acaba quando o corpo inteiro sai: k_vel_grupo)
        if (dentro > SAIU * ri || entre || de_grupo) {
            falta = select(saindo - 1u, u32(min(floor(1.0 / h + 0.5), 4094.0)), saindo == (F_POSTA >> F_SAINDO));
            // acabou de se soltar e ainda está dentro das outras peças: sem prazo
            if (na_peca && saindo == (F_POSTA >> F_SAINDO)) { falta = saindo; }
        }
        pd[i].flags = (pd[i].flags & ~(F_POSTA | F_ENTRE)) | (falta << F_SAINDO)
            | select(0u, F_DENTRO, de_grupo && (entre || dentro > SAIU * ri))
            | select(0u, F_ENTRE, entre && falta > 0u);
    }
    // dano por impacto (sólidos não granulares)
    if ((ki & (K_LIQUID | K_GAS | K_GRANULAR)) == 0u) {
        let dvi = imp * wi;
        if (dvi > DAMAGE_IMPACT_SPEED) {
            pd[i].damage = min(pd[i].damage + (dvi - DAMAGE_IMPACT_SPEED) * DAMAGE_IMPACT_RATE, 1.0);
        }
    }
    // registro (máximo durante a execução)
    var r = impact[i];
    if (imp > r.x) {
        r.x = imp;
        r.y = bitcast<f32>(imp_other);
    }
    if (spl > r.z) {
        r.z = spl;
        r.w = bitcast<f32>(spl_mat);
    }
    impact[i] = r;
}

@compute @workgroup_size(WG)
fn k_vel_apply(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    if (!is_live()) { return; }
    let i = lin_id(gid, nwg);
    if (i >= P.n) { return; }
    if (is_dead(i) || wa(i) <= 0.0) { return; }
    let d = delta[i];
    if (ruim(pos[i].xyz) || ruim(d.xyz)) {
        pos[i] = prev[i];
        vel[i] = vec4<f32>(0.0);
        atomicAdd(&ctrl.nan, 1u);
        return;
    }
    // pasta: a posição acompanha a velocidade corrigida
    if (d.w > 1.5) {
        pos[i] = vec4<f32>(prev[i].xyz + d.xyz * h_de(kindb[i]), 0.0);
        vel[i] = vec4<f32>(d.xyz, 0.0);
        return;
    }
    if (d.w > 0.5) { pos[i] = prev[i]; }
    vel[i] = vec4<f32>(d.xyz, 0.0);
}
