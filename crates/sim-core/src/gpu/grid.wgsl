// Grade em níveis por raio (solver/levels.rs) por counting sort e listas de vizinhos
// (solver/mod.rs::build_neighbors). Contagem por atomics inteiros, soma de prefixo em três
// níveis, espalhamento por atomics e ordenação de cada balde pelo índice original: a grade não
// depende da ordem dos atomics. Diferente da CPU, cada partícula varre todos os níveis (as
// menores com mais células, com poda), então a lista sai simétrica sem passada reversa.

@compute @workgroup_size(WG)
fn k_grid_count(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    if (!is_live()) { return; }
    let i = lin_id(gid, nwg);
    if (i >= P.n) { return; }
    if ((kindb[i] & K_GRID) == 0u) {
        pcell[i] = vec4<i32>(NO_CELL, NO_CELL, NO_CELL, 0);
        return;
    }
    let m = level_of(pd[i].radius);
    let c = level_cell(pos[i].xyz, m);
    pcell[i] = vec4<i32>(c, i32(m));
    atomicAdd(&cell_count[hash_cell(c, m)], 1u);
}

const SCAN_BLOCK: u32 = 1024u;
var<workgroup> scan_tmp: array<u32, 256>;
var<workgroup> scan_active: u32;

// lê `ctrl.live` de forma uniforme no workgroup (necessário antes de barreiras)
fn scan_is_active(t: u32) -> bool {
    if (t == 0u) {
        scan_active = ctrl.live;
    }
    return workgroupUniformLoad(&scan_active) != 0u;
}

// soma de prefixo exclusiva dentro de blocos de 1024 baldes (256 threads × 4)
@compute @workgroup_size(256)
fn k_scan_local(@builtin(workgroup_id) wid: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let t = lid.x;
    if (!scan_is_active(t)) { return; }
    let blk = wid.x + wid.y * DISPATCH_X;
    let base = blk * SCAN_BLOCK + t * 4u;
    let table = P.counts2.y;
    var v: array<u32, 4>;
    var s = 0u;
    for (var k = 0u; k < 4u; k = k + 1u) {
        var c = 0u;
        if (base + k < table) {
            c = atomicLoad(&cell_count[base + k]);
        }
        v[k] = c;
        s = s + c;
    }
    scan_tmp[t] = s;
    workgroupBarrier();
    // Hillis-Steele inclusivo
    for (var off = 1u; off < 256u; off = off * 2u) {
        var add = 0u;
        if (t >= off) {
            add = scan_tmp[t - off];
        }
        workgroupBarrier();
        scan_tmp[t] = scan_tmp[t] + add;
        workgroupBarrier();
    }
    var run = scan_tmp[t] - s;
    for (var k = 0u; k < 4u; k = k + 1u) {
        if (base + k < table) {
            cell_start[base + k] = run;
        }
        run = run + v[k];
    }
    if (t == 255u) {
        block_sums[blk] = scan_tmp[255];
    }
}

// soma de prefixo exclusiva dos totais dos blocos (um único workgroup)
@compute @workgroup_size(256)
fn k_scan_blocks(@builtin(local_invocation_id) lid: vec3<u32>) {
    let t = lid.x;
    if (!scan_is_active(t)) { return; }
    let table = P.counts2.y;
    let nb = (table + SCAN_BLOCK - 1u) / SCAN_BLOCK;
    let per = (nb + 255u) / 256u;
    let s0 = t * per;
    var s = 0u;
    for (var k = 0u; k < per; k = k + 1u) {
        if (s0 + k < nb) {
            s = s + block_sums[s0 + k];
        }
    }
    scan_tmp[t] = s;
    workgroupBarrier();
    for (var off = 1u; off < 256u; off = off * 2u) {
        var add = 0u;
        if (t >= off) {
            add = scan_tmp[t - off];
        }
        workgroupBarrier();
        scan_tmp[t] = scan_tmp[t] + add;
        workgroupBarrier();
    }
    var run = scan_tmp[t] - s;
    for (var k = 0u; k < per; k = k + 1u) {
        if (s0 + k < nb) {
            let c = block_sums[s0 + k];
            block_sums[s0 + k] = run;
            run = run + c;
        }
    }
    if (t == 255u) {
        cell_start[table] = scan_tmp[255];
    }
}

@compute @workgroup_size(WG)
fn k_scan_add(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    if (!is_live()) { return; }
    let b = lin_id(gid, nwg);
    if (b >= P.counts2.y) { return; }
    let s = cell_start[b] + block_sums[b / SCAN_BLOCK];
    cell_start[b] = s;
    atomicStore(&cell_cursor[b], s);
}

@compute @workgroup_size(WG)
fn k_grid_scatter(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    if (!is_live()) { return; }
    let i = lin_id(gid, nwg);
    if (i >= P.n) { return; }
    let c = pcell[i];
    if (c.x == NO_CELL) { return; }
    let slot = atomicAdd(&cell_cursor[hash_cell(c.xyz, u32(c.w))], 1u);
    sorted[slot] = i;
}

// ordena cada balde pelo índice original da partícula (a mesma ordem da CPU) e copia célula e
// posição em ordem
@compute @workgroup_size(WG)
fn k_grid_sort(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    if (!is_live()) { return; }
    let b = lin_id(gid, nwg);
    if (b >= P.counts2.y) { return; }
    let s = cell_start[b];
    let e = cell_start[b + 1u];
    for (var k = s + 1u; k < e; k = k + 1u) {
        let key = sorted[k];
        var j = k;
        loop {
            if (j <= s) { break; }
            let prevv = sorted[j - 1u];
            if (oid[prevv] <= oid[key]) { break; }
            sorted[j] = prevv;
            j = j - 1u;
        }
        sorted[j] = key;
    }
    for (var k = s; k < e; k = k + 1u) {
        let p = sorted[k];
        // célula + (classe | sala << 8 | nível << 16) e posição + raio juntos: a busca de vizinhos lê só
        // memória sequencial
        let pc = pcell[p];
        sorted_cell[k] = vec4<i32>(pc.xyz, i32((kindb[p] & 0xffu) | (pd[p].sala << 8u) | (u32(pc.w) << 16u)));
        sorted_pos[k] = vec4<f32>(pos[p].xyz, pd[p].radius);
    }
    // zera a contagem para o próximo subpasso (dispensa um despacho de limpeza)
    atomicStore(&cell_count[b], 0u);
}

// lista em construção: as MAX_NEIGHBORS de superfície mais próxima (chave: distância − raio dela), empate
// pelo menor índice original. As distâncias só são refeitas se a lista encher: guardar 64 delas por
// partícula num arranjo privado ia para a memória lenta da placa e triplicava o custo da busca
var<private> vz_c: u32;
var<private> vz_cheia: bool;

fn folga_de(xi: vec3<f32>, j: u32) -> f32 {
    let d = xi - pos[j].xyz;
    return sqrt(dot(d, d)) - pd[j].radius;
}

fn guardar(base: u32, j: u32, xi: vec3<f32>) {
    if (vz_c < MAX_NEIGHBORS) {
        nbr[base + vz_c] = j;
        vz_c = vz_c + 1u;
        return;
    }
    vz_cheia = true;
    var pior = 0u;
    var f_pior = folga_de(xi, nbr[base]);
    for (var q = 1u; q < MAX_NEIGHBORS; q = q + 1u) {
        let f = folga_de(xi, nbr[base + q]);
        if (f > f_pior || (f == f_pior && oid[nbr[base + q]] > oid[nbr[base + pior]])) {
            pior = q;
            f_pior = f;
        }
    }
    let folga = folga_de(xi, j);
    if (folga < f_pior || (folga == f_pior && oid[j] < oid[nbr[base + pior]])) {
        nbr[base + pior] = j;
    }
}

fn interna(i: u32, j: u32, ki: u32) -> bool {
    let b = pd[i].body;
    return b != 0u && pd[j].body == b && ((ki | kindb[j]) & K_NOSELF) != 0u;
}

fn examinar(i: u32, base: u32, xi: vec3<f32>, ri: f32, ki: u32, r2: f32, k: u32) {
    let j = sorted[k];
    let sp = sorted_pos[k];
    let dd = xi - sp.xyz;
    let d2 = dot(dd, dd);
    if (j != i && d2 < r2) {
        let classe = u32(sorted_cell[k].w);
        if (((classe >> 8u) & 0xffu) != pd[i].sala) { return; }
        let cut = neighbor_cutoff(ri, sp.w, ki, classe & 0xffu);
        // as do próprio corpo que não colidem com ela só interessam ao calor
        if (d2 < cut * cut && (ctrl.internas != 0u || !interna(i, j, ki))) { guardar(base, j, xi); }
    }
}

@compute @workgroup_size(WG)
fn k_neighbors(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    if (!is_live()) { return; }
    let i = lin_id(gid, nwg);
    if (i >= P.n) { return; }
    let xi = pos[i].xyz;
    let ki = kindb[i];
    // quem dorme não tem lista; as fixas só a usam para o calor
    let parada = wbuf[i] <= 0.0 && (ki & K_KINEMATIC) == 0u;
    atomicStore(&ext[i].n, 0u);
    if (ctrl.internas == 0u) {
        build_pos[i] = vec4<f32>(xi, 0.0);
    } else if (!parada && (ki & K_NOSELF) == 0u) {
        // passada do calor: esta lista já serve
        if (cheia[i] != 0u) { atomicAdd(&ctrl.estouro_agora, 1u); }
        return;
    }
    vz_c = 0u;
    vz_cheia = false;
    let quer = (ki & (K_GRID | K_SLEEP)) == K_GRID && (!parada || ctrl.internas != 0u);
    if (quer) {
        let ri = pd[i].radius;
        let liq = (ki & K_LIQUID) != 0u;
        let base = neighbors_start(i);
        for (var m = 0u; m < P.lv_info.x; m = m + 1u) {
            if (P.lv_rmax[m] <= 0.0) { continue; }
            let cell = P.lv_cell[m];
            let reach = level_reach(ri, liq, m);
            // células além do alcance são puladas (folga contra arredondamento)
            let reach_p = reach * (1.0 + 1e-5);
            let r2 = reach_p * reach_p;
            let kk = max(i32(ceil(reach / cell)), 1);
            let ci = level_cell(xi, m);
            // só as células ocupadas do nível
            var d0 = max(vec3<i32>(-kk), P.lv_lo[m].xyz - ci);
            var d1 = min(vec3<i32>(kk), P.lv_hi[m].xyz - ci);
            if (P.dim2 != 0u) { d0.z = 0; d1.z = 0; }
            if (any(d1 < d0)) { continue; }
            let lado = vec3<f32>(d1 - d0 + vec3<i32>(1));
            if (lado.x * lado.y * lado.z > 4.0 * f32(P.lv_info.z)) {
                // mais células que partículas: olha todas (mesmo conjunto)
                for (var k = 0u; k < P.lv_info.z; k = k + 1u) {
                    if ((u32(sorted_cell[k].w) >> 16u) == m) {
                        examinar(i, base, xi, ri, ki, r2, k);
                    }
                }
                continue;
            }
            let lo = vec3<f32>(ci) * cell;
            let d_lo = max(xi - lo, vec3<f32>(0.0));
            let d_hi = max((lo + vec3<f32>(cell)) - xi, vec3<f32>(0.0));
            for (var dz = d0.z; dz <= d1.z; dz = dz + 1) {
                var ez = 0.0;
                if (dz < 0) { ez = d_lo.z + f32(-dz - 1) * cell; } else if (dz > 0) { ez = d_hi.z + f32(dz - 1) * cell; }
                for (var dy = d0.y; dy <= d1.y; dy = dy + 1) {
                    var ey = 0.0;
                    if (dy < 0) { ey = d_lo.y + f32(-dy - 1) * cell; } else if (dy > 0) { ey = d_hi.y + f32(dy - 1) * cell; }
                    for (var dx = d0.x; dx <= d1.x; dx = dx + 1) {
                        var ex = 0.0;
                        if (dx < 0) { ex = d_lo.x + f32(-dx - 1) * cell; } else if (dx > 0) { ex = d_hi.x + f32(dx - 1) * cell; }
                        if (ex * ex + ey * ey + ez * ez >= r2) { continue; }
                        let nc = ci + vec3<i32>(dx, dy, dz);
                        let b = hash_cell(nc, m);
                        let e = cell_start[b + 1u];
                        for (var k = cell_start[b]; k < e; k = k + 1u) {
                            let sc = sorted_cell[k];
                            if (all(sc.xyz == nc) && (u32(sc.w) >> 16u) == m) {
                                examinar(i, base, xi, ri, ki, r2, k);
                            }
                        }
                    }
                }
            }
        }
    }
    nbr_count[i] = vz_c;
    cheia[i] = select(0u, 1u, vz_cheia);
    if (vz_cheia) { atomicAdd(&ctrl.estouro_agora, 1u); }
}

// Excedentes (solver/mod.rs::completar): se `i` lista `j` e a lista de `j` encheu sem `i`, `i` entra no
// excedente de `j`. Conta, reserva a faixa, preenche e ordena pelo índice original (a ordem dos
// atomics não aparece no resultado). O total cabe sempre: não passa do das listas base.
fn falta_em(i: u32, j: u32) -> bool {
    if (cheia[j] == 0u) { return false; }
    let bj = neighbors_start(j);
    let cj = nbr_count[j];
    for (var k = 0u; k < cj; k = k + 1u) {
        if (nbr[bj + k] == i) { return false; }
    }
    return true;
}

fn sem_estouro() -> bool {
    return ctrl.live == 0u || atomicLoad(&ctrl.estouro_agora) == 0u;
}

@compute @workgroup_size(WG)
fn k_ext_contar(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    if (sem_estouro()) { return; }
    let i = lin_id(gid, nwg);
    if (i >= P.n) { return; }
    let base = neighbors_start(i);
    let cnt = nbr_count[i];
    for (var q = 0u; q < cnt; q = q + 1u) {
        let j = nbr[base + q];
        if (falta_em(i, j)) { atomicAdd(&ext[j].n, 1u); }
    }
}

@compute @workgroup_size(WG)
fn k_ext_reservar(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    if (sem_estouro()) { return; }
    let j = lin_id(gid, nwg);
    if (j >= P.n) { return; }
    let n = atomicLoad(&ext[j].n);
    atomicStore(&ext[j].cur, 0u);
    if (n > 0u) { ext[j].off = atomicAdd(&ctrl.extra_total, n); }
}

@compute @workgroup_size(WG)
fn k_ext_encher(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    if (sem_estouro()) { return; }
    let i = lin_id(gid, nwg);
    if (i >= P.n) { return; }
    let base = neighbors_start(i);
    let cnt = nbr_count[i];
    for (var q = 0u; q < cnt; q = q + 1u) {
        let j = nbr[base + q];
        if (falta_em(i, j)) { extra[ext[j].off + atomicAdd(&ext[j].cur, 1u)] = i; }
    }
}

// desce o item `r` no monte de `n` itens que começa em `o`
fn descer(o: u32, r: u32, n: u32) {
    var p = r;
    let v = extra[o + p];
    loop {
        var f = 2u * p + 1u;
        if (f >= n) { break; }
        if (f + 1u < n && oid[extra[o + f + 1u]] > oid[extra[o + f]]) { f = f + 1u; }
        if (oid[extra[o + f]] <= oid[v]) { break; }
        extra[o + p] = extra[o + f];
        p = f;
    }
    extra[o + p] = v;
}

@compute @workgroup_size(WG)
fn k_ext_ordenar(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    if (sem_estouro()) { return; }
    let j = lin_id(gid, nwg);
    if (j >= P.n) { return; }
    let n = atomicLoad(&ext[j].n);
    if (n < 2u) { return; }
    let o = ext[j].off;
    // heapsort: centenas de grãos numa pedra não podem custar o quadrado
    for (var r = n / 2u; r > 0u; r = r - 1u) { descer(o, r - 1u, n); }
    for (var fim = n - 1u; fim > 0u; fim = fim - 1u) {
        let t = extra[o];
        extra[o] = extra[o + fim];
        extra[o + fim] = t;
        descer(o, 0u, fim);
    }
}
