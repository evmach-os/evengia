//! Montagem e gravação de um quadro: o que aparece, o que projeta sombra, a ordem dos
//! transparentes e os passes.

use super::*;

/// Listas prontas de um quadro.
struct Quadro {
    terreno: Vec<Range<u32>>,
    horizonte: Vec<Range<u32>>,
    objetos: Vec<Chamada>,
    gramado: Vec<super::gramado::Moita>,
    modelos: Vec<ChamadaModelo>,
    sombras_sol: Vec<ListaSombra>,
    /// Vista de cima a refazer (`None` = a que está no mapa vale).
    teto: Option<ListaSombra>,
    /// `None` = o mapa da face continua valendo.
    sombras_luzes: Vec<Option<ListaSombra>>,
    transparentes: Vec<Transparente>,
    marcas: u32,
    contorno: Option<Contorno>,
    particulas: Range<u32>,
    linhas: u32,
    icones: u32,
    chuva: u32,
    tem_chama: bool,
    bloom: bool,
    dimensao3: bool,
    /// História que recebe a cena acumulada (`None` = sem acúmulo no tempo).
    temporal: Option<usize>,
}

/// Desenho transparente, já na ordem.
enum Transparente {
    Agua(u64),
    Gas(Range<u32>),
    Modelo(ChamadaModelo),
    Sprites(usize, Range<u32>),
    /// Imagem, lote e faixa na ordem de desenho.
    Emissor(usize, u32, Range<u32>),
    Chama(u32),
}

#[derive(Default)]
struct Contorno {
    objetos: Vec<Chamada>,
    modelos: Vec<ChamadaModelo>,
    particulas: u32,
    sprites: Vec<(usize, u32)>,
}

fn caixa_uniao(caixa: &mut Aabb, b: &Aabb) {
    if b.min.is_finite() && b.max.is_finite() && b.min.x <= b.max.x {
        caixa.grow(b.min);
        caixa.grow(b.max);
    }
}

/// Distância do ponto mais fundo da caixa ao longo da vista.
fn fundo(b: &Aabb, olho: Vec3, frente: Vec3) -> f32 {
    let c = (b.min + b.max) * 0.5;
    let m = (b.max - b.min) * 0.5;
    (c - olho).dot(frente) + frente.abs().dot(m)
}

/// Parte da copa que a sombra desenha: `SOMBRA_DA_COPA` × 1,3 em `arvore.wgsl`.
const FRACAO_NA_SOMBRA: f32 = 0.65;

impl Renderer {
    /// Monta o quadro na CPU, envia os dados e grava os passes.
    #[allow(clippy::too_many_lines)]
    pub(super) fn encode(
        &mut self,
        scene: &RenderScene,
        camera: &CameraPose,
        target: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        w: u32,
        h: u32,
        esperar: bool,
    ) -> Result<[wgpu::CommandBuffer; 3], RenderError> {
        let t0 = Instant::now();
        let mut etapas = Etapas::nova();
        let modo_saida = output_mode(format)?;
        let (nivel, escala) = if esperar && self.quality == QualityPreset::Auto {
            (QualityPreset::Alta, 1.0)
        } else {
            self.effective_quality()
        };
        let settings = nivel.settings();
        let interno = |v: u32| ((v as f32 * escala).round() as u32).clamp(1, v);
        let (wi, hi) = (interno(w), interno(h));
        self.ensure_resources(&settings, wi, hi);
        let composite_idx = self.composite_for(format);
        etapas.fim("alvos e pipelines");
        let mut stats = FrameStats {
            width: w,
            height: h,
            escala,
            nivel,
            ..FrameStats::default()
        };
        let mut r = std::mem::take(&mut self.rascunho);
        let q = self.preparar(
            scene,
            camera,
            &settings,
            wi,
            hi,
            esperar,
            &mut r,
            &mut stats,
            &mut etapas,
        );
        self.enviar_pos(scene, &q, &settings, modo_saida, escala);
        etapas.fim("uniforms");
        self.rascunho = r;
        let t_cpu = t0.elapsed().as_secs_f64() * 1000.0;
        let eu = &*self;
        let novo = |label| {
            eu.device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some(label) })
        };
        // fechar um codificador custa mais que gravá-lo: um por thread
        let ((sombras, cena), pos) = crate::tarefas::no_quadro(|| {
            rayon::join(
                || {
                    rayon::join(
                        || {
                            let mut e = novo("render: sombras");
                            eu.gravar_sombras(&mut e, &q);
                            e.finish()
                        },
                        || {
                            let mut e = novo("render: cena");
                            eu.gravar_cena(&mut e, &q);
                            e.finish()
                        },
                    )
                },
                || {
                    let mut e = novo("render: pós");
                    eu.gravar_pos(&mut e, &q, target, composite_idx);
                    e.finish()
                },
            )
        });
        let acumula = q.temporal.is_some();
        stats.cpu_ms = t_cpu;
        stats.encode_ms = t0.elapsed().as_secs_f64() * 1000.0 - t_cpu;
        etapas.fim("gravação dos comandos");
        stats.pior_etapa = etapas.pior;
        if !esperar && t_cpu + stats.encode_ms > ENGASGO_MS {
            tracing::warn!(
                "engasgo no desenho: {:.0} ms, {:.0} em \"{}\"",
                t_cpu + stats.encode_ms,
                etapas.pior.1,
                etapas.pior.0
            );
        }
        self.stats = stats;
        self.contar_pendencias(acumula);
        Ok([sombras, cena, pos])
    }

    /// Escolhe o que aparece e envia os dados à GPU.
    #[allow(clippy::too_many_lines)]
    fn preparar(
        &mut self,
        scene: &RenderScene,
        camera: &CameraPose,
        settings: &QualitySettings,
        w: u32,
        h: u32,
        esperar: bool,
        r: &mut Rascunho,
        stats: &mut FrameStats,
        etapas: &mut Etapas,
    ) -> Quadro {
        self.quadro += 1;
        self.malhas.comecar();
        self.modelos.comecar();
        self.imagens.comecar();
        self.agua_gpu.comecar();
        self.rastros.comecar();
        let aspect = w as f32 / h as f32;
        let dim3 = scene.dim == Dim::D3;
        let heat = self.debug_view.is_heatmap();
        let proj = inverter_profundidade(camera.projection_matrix(aspect));
        let view = camera.view_matrix();
        let tronco = Tronco::de(proj * view);
        let (olho, frente) = (camera.position, camera.forward());
        let sky = ceu(scene);
        let alcance = if dim3 {
            settings.draw_distance
        } else {
            f32::INFINITY
        };
        let mut verba = ENVIO_POR_QUADRO;
        let mut caixa = Aabb::EMPTY;

        // ------------------------------------------------------------ partículas e água
        let malhas = self.visual_mode == VisualMode::Malhas && !heat;
        let vista = self.debug_view;
        let solver = scene.posicoes.is_some() && self.divide_a_placa();
        stats.gpu_positions = solver;
        let onde = Alcance {
            tronco,
            olho,
            desenho: settings.particle_distance,
            sombra: settings.shadow_distance,
        };
        let particulas = &mut r.particulas;
        crate::tarefas::no_quadro(|| {
            prepare::pack_particles(
                particulas,
                scene,
                vista,
                dim3 && scene.reconstruct_liquids,
                malhas,
                solver,
                &onde,
            );
        });
        let p = &mut r.particulas;
        if let Some(b) = &p.bounds {
            caixa_uniao(&mut caixa, b);
        }
        stats.covered_particles = p.cobertas;
        stats.opaque_particles = p.vistas().len();
        stats.liquid_particles = p.gotas.len();
        let raio = if p.gotas.is_empty() {
            0.05
        } else {
            // arredondado: a média muda um pouco a cada passo e a grade precisa ficar parada
            let m = p.gotas.iter().map(|g| g.raio).sum::<f32>() / p.gotas.len() as f32;
            ((m / 0.0025).round() * 0.0025).max(0.0025)
        };
        let params = SurfaceParams::for_radius(raio, settings);
        if !dim3 {
            self.agua.em_colunas(false);
        } else {
            self.agua.em_colunas(self.alturas.is_some());
        }
        self.agua.olhar_de(olho);
        self.agua.na_sessao(scene.sessao);
        stats.surface_cached = !self
            .agua
            .atualizar(&p.gotas, &params, &scene.solidos, esperar);
        let medidas = self.agua.medidas();
        stats.surface_ms = medidas.ms;
        stats.surface_blocks = medidas.refeitos;
        if let Some(a) = &mut self.alturas {
            let mapa = self.agua.mapa();
            a.preparar(
                &self.device,
                &self.queue,
                &self.layouts,
                mapa,
                &p.gotas,
                esperar,
            );
            stats.surface_heights = a.vezes();
        }

        r.itens.clear();
        let mut blocos: Vec<Arc<MalhaAgua>> = Vec::new();
        for b in self.agua.blocos() {
            caixa_uniao(&mut caixa, &b.limites);
            if malhas::visivel(&b.limites, &tronco, olho, alcance) {
                blocos.push(b.clone());
            }
        }

        etapas.fim("partículas e água");
        // ------------------------------------------------------------ superfícies prontas
        let mut opacas: Vec<Arc<VisualMesh>> = Vec::new();
        for s in &scene.surfaces {
            let (_, g, uso) = self.superficies.entry(chave(s)).or_insert_with(|| {
                let g = match prepare::superficie_opaca(s) {
                    Some(m) => SuperficieGpu::Opaca(Arc::new(m)),
                    None => SuperficieGpu::Liquida(superficie_liquida(s)),
                };
                (s.clone(), g, 0)
            });
            *uso = self.quadro;
            match g {
                SuperficieGpu::Liquida(Some(m)) => {
                    if malhas::visivel(&m.limites, &tronco, olho, f32::INFINITY) {
                        blocos.push(m.clone());
                    }
                }
                SuperficieGpu::Liquida(None) => {}
                SuperficieGpu::Opaca(m) => opacas.push(m.clone()),
            }
        }
        let quadro = self.quadro;
        self.superficies.retain(|_, (_, _, uso)| *uso + 2 > quadro);
        for (k, b) in blocos.iter().enumerate() {
            self.agua_gpu.garantir(&self.device, b);
            stats.water_triangles += b.indices.len() / 3;
            r.itens.push(Item {
                camada: 0,
                fundo: fundo(&b.limites, olho, frente),
                tipo: Tipo::Agua,
                indice: k as u32,
            });
        }

        etapas.fim("superfícies prontas");
        // ------------------------------------------------------------ terreno
        match &scene.terrain {
            Some(t) if !t.indices.is_empty() => {
                if self
                    .terrain
                    .as_ref()
                    .is_none_or(|g| g.revisao != t.revision)
                {
                    self.terrain = Some(TerrenoGpu::novo(&self.device, t));
                }
            }
            _ => self.terrain = None,
        }
        if let Some(t) = &self.terrain {
            caixa_uniao(&mut caixa, &t.limites);
        }
        match scene.horizonte.as_ref().filter(|_| !heat) {
            Some(t) => {
                if self
                    .horizonte
                    .as_ref()
                    .is_none_or(|g| g.revisao != t.revision)
                {
                    self.horizonte = Some(TerrenoGpu::novo(&self.device, t));
                }
            }
            None => self.horizonte = None,
        }

        etapas.fim("terreno");
        // ------------------------------------------------------------ objetos
        // poses: neutra, da cena, dos modelos
        r.bases.clear();
        r.bases.push(0);
        let desvio = 1u32;
        let mut objetos: Vec<crate::scene::ObjetoCena> = Vec::new();
        for m in &opacas {
            if let Some(b) = m.limites() {
                // a pose neutra é a primeira do buffer
                objetos.push(crate::scene::ObjetoCena {
                    malha: m.clone(),
                    poses: 0..1,
                    instancias: 1,
                    indices: 0,
                    limites: b,
                    destaque: false,
                });
            }
        }
        let lista: &[crate::scene::ObjetoCena] = if malhas { &scene.objetos } else { &[] };
        let perto = |b: &Aabb| distancia(olho, b) <= alcance;
        let mut chamadas_opacas = Vec::new();
        for o in objetos.iter().chain(lista) {
            if perto(&o.limites) {
                caixa_uniao(&mut caixa, &o.limites);
            }
        }
        let visiveis = malhas::juntar(
            lista,
            desvio,
            |o| malhas::visivel(&o.limites, &tronco, olho, alcance),
            &mut r.bases,
            &mut r.ordem,
        );
        chamadas_opacas.extend(malhas::juntar(
            &objetos,
            0,
            |o| malhas::visivel(&o.limites, &tronco, olho, alcance),
            &mut r.bases,
            &mut r.ordem,
        ));
        chamadas_opacas.extend(visiveis);
        for o in objetos.iter().chain(lista) {
            if malhas::visivel(&o.limites, &tronco, olho, alcance) {
                let quantos = match o.indices {
                    0 => o.malha.indices().len(),
                    n => n as usize,
                };
                let t = quantos / 3 * o.instancias as usize;
                stats.visual_meshes += 1;
                stats.visual_triangles += t;
            } else {
                stats.culled_meshes += 1;
            }
        }
        stats.mesh_triangles = stats.visual_triangles;

        etapas.fim("objetos");
        // ------------------------------------------------------------ modelos
        r.poses.clear();
        r.parcelas.clear();
        let desvio_modelos = desvio + scene.poses.len() as u32;
        for m in &scene.modelos {
            self.imagens.notar = m.na_camera.is_some() || {
                let b = crate::hibridos::transformar_caixa(&m.modelo.limites, &m.transform);
                let d = b.center().distance(camera.position);
                notavel(
                    b.size().length() * 0.5,
                    d,
                    camera.projection_matrix(1.0).y_axis.y,
                )
            };
            let pronto = self.modelos.garantir(
                &self.device,
                &self.queue,
                &self.layouts,
                &self.amostradores,
                &mut self.imagens,
                m,
                esperar,
                &mut verba,
            );
            if pronto {
                self.modelos.montar(
                    &self.device,
                    &self.queue,
                    m,
                    &scene.matrizes,
                    &scene.pesos,
                    camera,
                    &proj,
                    settings.lod_bias,
                    alcance,
                    desvio_modelos,
                    &mut r.poses,
                    &mut r.parcelas,
                );
            }
        }
        for x in &r.parcelas {
            caixa_uniao(&mut caixa, &x.limites);
        }
        for (k, x) in r.parcelas.iter().enumerate() {
            if x.vista && tronco.ve(&x.limites) {
                stats.model_parts += 1;
                if x.chave.modo == 2 {
                    r.itens.push(Item {
                        camada: 0,
                        fundo: ((x.limites.min + x.limites.max) * 0.5 - olho).dot(frente),
                        tipo: Tipo::Modelo,
                        indice: k as u32,
                    });
                }
            }
        }

        etapas.fim("modelos e texturas");
        // ------------------------------------------------------------ sprites
        for (k, s) in scene.sprites.iter().enumerate() {
            let meia = (s.direita.length_squared() + s.cima.length_squared()).sqrt();
            if !s.centro.is_finite()
                || !tronco.ve_esfera(s.centro, meia)
                || s.centro.distance(olho) - meia > alcance
            {
                continue;
            }
            let escala = camera.projection_matrix(1.0).y_axis.y;
            self.imagens.notar = notavel(meia, s.centro.distance(olho), escala);
            let pronta = self.imagens.garantir(
                &self.device,
                &self.queue,
                &self.layouts.imagem,
                &self.amostradores,
                &s.textura,
                esperar,
                &mut verba,
            );
            if pronta {
                stats.sprites += 1;
                r.itens.push(Item {
                    camada: s.camada,
                    fundo: (s.centro - olho).dot(frente),
                    tipo: Tipo::Sprite,
                    indice: k as u32,
                });
            }
        }

        etapas.fim("sprites");
        // ------------------------------------------------------------ emissores e gás
        r.lotes_emissor.clear();
        r.ordem_emissor.clear();
        if !heat {
            for e in &scene.emissores {
                let mut imagem = 0;
                if let Some(t) = &e.textura {
                    self.imagens.notar = e.transform.translation.distance(olho) <= PERTO;
                    if !self.imagens.garantir(
                        &self.device,
                        &self.queue,
                        &self.layouts.imagem,
                        &self.amostradores,
                        t,
                        esperar,
                        &mut verba,
                    ) {
                        continue;
                    }
                    imagem = chave(t);
                }
                let c = e.transform.translation;
                for l in self.rastros.lotes(e) {
                    // alcance das partículas: o que a velocidade e a gravidade levam na vida
                    let vida = l.vida_vel[1];
                    let raio = l.forma[1]
                        + l.vida_vel[2].abs().max(l.vida_vel[3].abs()) * vida
                        + 0.5 * l.forma[2].abs() * vida * vida
                        + l.tamanho[0].max(l.tamanho[1])
                        + (Vec3::from_slice(&l.rastro[types::RASTRO - 1]) - c).length();
                    if !tronco.ve_esfera(c, raio) || c.distance(olho) - raio > alcance {
                        continue;
                    }
                    // o jato da roda se estende por onde ela passou
                    let meio = if l.tempo[3] > 0.0 {
                        (c + Vec3::from_slice(&l.rastro[types::RASTRO - 1])) * 0.5
                    } else {
                        c
                    };
                    r.itens.push(Item {
                        camada: 0,
                        fundo: (meio - olho).dot(frente),
                        tipo: Tipo::Emissor,
                        indice: r.lotes_emissor.len() as u32,
                    });
                    r.lotes_emissor.push((l, imagem));
                }
            }
        }
        stats.emitters = r.lotes_emissor.len();
        for (k, g) in r.particulas.gas.iter().enumerate() {
            r.itens.push(Item {
                camada: 0,
                fundo: (Vec3::from_slice(&g.pos_radius) - olho).dot(frente),
                tipo: Tipo::Gas,
                indice: k as u32,
            });
        }
        stats.gas_particles = r.particulas.gas.len();

        for (k, c) in scene.chamas.iter().enumerate() {
            if heat || !dim3 || !malhas::visivel(&c.caixa, &tronco, olho, alcance) {
                continue;
            }
            r.itens.push(Item {
                camada: 0,
                fundo: ((c.caixa.min + c.caixa.max) * 0.5 - olho).dot(frente),
                tipo: Tipo::Chama,
                indice: k as u32,
            });
        }

        etapas.fim("emissores e gás");
        // ------------------------------------------------------------ ordem dos transparentes
        efeitos::ordenar(&mut r.itens, !dim3);
        r.gas.clear();
        r.sprites.clear();
        let mut transparentes = Vec::new();
        let mut chamas = Vec::new();
        let imagem_de = |i: u32| chave(&scene.sprites[i as usize].textura);
        for l in efeitos::lotes(&r.itens, |a, b| imagem_de(a) == imagem_de(b)) {
            let itens = &r.itens[l.itens];
            let i = itens[0].indice;
            transparentes.push(match l.tipo {
                Tipo::Agua => Transparente::Agua(blocos[i as usize].revisao),
                Tipo::Gas => {
                    let ini = r.gas.len() as u32;
                    r.gas
                        .extend(itens.iter().map(|x| r.particulas.gas[x.indice as usize]));
                    Transparente::Gas(ini..r.gas.len() as u32)
                }
                Tipo::Sprite => {
                    let ini = r.sprites.len() as u32;
                    r.sprites.extend(
                        itens
                            .iter()
                            .map(|x| efeitos::sprite(&scene.sprites[x.indice as usize])),
                    );
                    Transparente::Sprites(imagem_de(i), ini..r.sprites.len() as u32)
                }
                Tipo::Modelo => {
                    let x = &r.parcelas[i as usize];
                    let ini = r.bases.len() as u32;
                    r.bases.push(x.pose);
                    Transparente::Modelo(ChamadaModelo {
                        chave: x.chave,
                        instancias: ini..ini + 1,
                    })
                }
                Tipo::Emissor => {
                    let (u, imagem) = &r.lotes_emissor[i as usize];
                    let ini = r.ordem_emissor.len() as u32;
                    let n = efeitos::ordem_do_lote(
                        u,
                        !dim3,
                        olho,
                        frente,
                        &mut r.chaves_emissor,
                        &mut r.ordem_emissor,
                    );
                    Transparente::Emissor(*imagem, i, ini..ini + n)
                }
                Tipo::Chama => {
                    chamas.push(i);
                    Transparente::Chama(chamas.len() as u32 - 1)
                }
            });
        }

        stats.flames = chamas.len();
        if !chamas.is_empty() {
            let exposicao = if scene.post.auto_exposure {
                sky.exposure
            } else {
                1.0
            };
            let (device, fila) = (&self.device, &self.queue);
            self.chamas
                .get_or_insert_with(|| chamas::ChamasGpu::new(device, fila, &self.layouts.chamas))
                .enviar(
                    fila,
                    &scene.chamas,
                    &chamas,
                    olho,
                    settings,
                    exposicao,
                    scene.environment.time_s,
                    (device, &self.layouts.chamas),
                );
        }

        etapas.fim("ordem dos transparentes");
        // ------------------------------------------------------------ luzes e sombras
        let sem_luzes = heat || !dim3 && scene.luzes.is_empty();
        self.luzes.montar(
            if sem_luzes { &[] } else { &scene.luzes },
            camera,
            &proj,
            if dim3 {
                settings.local_shadows as usize
            } else {
                0
            },
            settings.local_shadow_size,
        );
        stats.lights = self.luzes.quantas;
        // criado quando a cena tem lâmpada com sombra, não quando a primeira entra na vista: é grande
        if settings.local_shadows > 0 && scene.luzes.iter().any(|l| l.sombras) {
            self.garantir_sombra_local(settings.local_shadow_size);
        }
        let luz_acima = sky.light_dir.y > 0.02 && sky.light_radiance.max_element() > 1e-3;
        let com_sol = scene.sol.is_none_or(|s| s.sombras);
        let cascatas = if dim3 && !heat && luz_acima && com_sol && caixa.min.x <= caixa.max.x {
            let s = QualitySettings {
                shadow_map_size: self.shadow.size,
                ..*settings
            };
            // o sol anda a cada passo; o mapa gira em degraus pequenos, senão toda borda de sombra
            // rasteja o tempo todo
            let sol = sky.light_dir.normalize_or(Vec3::Y);
            if esperar || self.sol_das_sombras.dot(sol) < 0.2f32.to_radians().cos() {
                self.sol_das_sombras = sol;
            }
            sombras::cascatas(camera, aspect, self.sol_das_sombras, &caixa, &s)
        } else {
            Vec::new()
        };
        let faixa_sol = r.particulas.sombras();
        let mut sombras_sol = Vec::with_capacity(cascatas.len());
        for c in &cascatas {
            sombras_sol.push(self.lista_sombra(
                c,
                camera.position,
                lista,
                desvio,
                r,
                faixa_sol.clone(),
            ));
        }
        let (vista_teto, lista_teto) =
            self.montar_teto(scene, olho, lista, desvio, r, stats, esperar);
        // partículas perto de cada luz com sombra, copiadas para uma faixa própria
        let mut sombras_luzes = Vec::with_capacity(self.luzes.faces.len());
        let n_opacas = r.particulas.opaque.len();
        let mut faixa_de = BTreeMap::new();
        // luz que troca de lugar nos mapas (ou anda) refaz as faces na hora; as outras se revezam,
        // uma por quadro: a sombra de quem passa por uma lâmpada atrasa no máximo três quadros
        let mut refaz = [false; FACES_MAX];
        let mut com_mapa = 0u64;
        for l in &self.luzes.uniform.luzes[..self.luzes.quantas] {
            if l.sombra[1] < 0.0 {
                continue;
            }
            let primeira = l.sombra[1] as usize;
            let chave = Some((l.pos_alcance.map(f32::to_bits), l.dir_cos.map(f32::to_bits)));
            let vez = (self.quadro + com_mapa).is_multiple_of(luzes::LUZES_SOMBRA_MAX as u64);
            com_mapa += 1;
            if esperar || vez || self.faces_prontas[primeira] != chave {
                refaz[primeira] = true;
                self.faces_prontas[primeira] = chave;
            } else {
                continue;
            }
            let (c, alcance) = (Vec3::from_slice(&l.pos_alcance), l.pos_alcance[3]);
            let ini = r.particulas.opaque.len();
            for k in 0..n_opacas {
                let x = r.particulas.opaque[k];
                let o = r.particulas.origem[k];
                let d = o.truncate().distance(c);
                // a partícula que envolve a luz (lâmpada, brasa) não a apaga
                if d < alcance && d > o.w * 1.5 {
                    r.particulas.opaque.push(x);
                }
            }
            faixa_de.insert(
                l.sombra[1] as usize,
                ini as u32..r.particulas.opaque.len() as u32,
            );
        }
        let primeiras: Vec<usize> = self.luzes.uniform.luzes[..self.luzes.quantas]
            .iter()
            .filter(|l| l.sombra[1] >= 0.0)
            .map(|l| l.sombra[1] as usize)
            .collect();
        for k in 0..self.luzes.faces.len() {
            let f = self.luzes.faces[k];
            // a luz da face é a da última primeira-face até aqui
            let primeira = primeiras
                .iter()
                .rev()
                .find(|p| **p <= k)
                .copied()
                .unwrap_or(0);
            sombras_luzes.push(if refaz[primeira] {
                let faixa = faixa_de.get(&primeira).cloned().unwrap_or(0..0);
                Some(self.lista_sombra(&f, camera.position, lista, desvio, r, faixa))
            } else {
                None
            });
        }

        etapas.fim("luzes e sombras");
        // ------------------------------------------------------------ modelos opacos e contorno
        r.ordem_modelos.clear();
        r.ordem_modelos.extend(
            r.parcelas
                .iter()
                .filter(|x| x.vista && x.chave.modo != 2 && tronco.ve(&x.limites))
                .map(|x| (x.chave, x.pose)),
        );
        let modelos = modelos::juntar(&mut r.ordem_modelos, &mut r.bases);
        let contorno = if heat {
            None
        } else {
            let mut c = Contorno {
                particulas: r.particulas.contorno.len() as u32,
                ..Contorno::default()
            };
            c.objetos = malhas::juntar(
                lista,
                desvio,
                |o| o.destaque && malhas::visivel(&o.limites, &tronco, olho, alcance),
                &mut r.bases,
                &mut r.ordem,
            );
            r.ordem_modelos.clear();
            r.ordem_modelos.extend(
                r.parcelas
                    .iter()
                    .filter(|x| x.vista && x.destaque && tronco.ve(&x.limites))
                    .map(|x| (x.chave, x.pose)),
            );
            c.modelos = modelos::juntar(&mut r.ordem_modelos, &mut r.bases);
            for t in &transparentes {
                if let Transparente::Sprites(img, faixa) = t {
                    c.sprites.extend(
                        faixa
                            .clone()
                            .filter(|&k| r.sprites[k as usize].centro[3] > 0.5)
                            .map(|k| (*img, k)),
                    );
                }
            }
            let vazio = c.objetos.is_empty()
                && c.modelos.is_empty()
                && c.sprites.is_empty()
                && c.particulas == 0;
            (!vazio).then_some(c)
        };

        // malhas usadas por algum passe
        for o in objetos.iter().chain(lista) {
            if perto(&o.limites) && !o.malha.indices().is_empty() {
                self.malhas.garantir(&self.device, &o.malha);
                if Parte::de(&o.malha) != Parte::Comum {
                    self.arvores.garantir(
                        &self.device,
                        &self.queue,
                        &self.layouts.arvore,
                        settings.anisotropy,
                    );
                }
            }
        }
        stats.uploaded_meshes = self.malhas.enviadas;

        etapas.fim("chamadas");
        // ------------------------------------------------------------ envio
        let (dev, fila) = (self.device.clone(), self.queue.clone());
        // as poses da cena e dos modelos num bloco só, com a neutra na frente
        r.todas_poses.clear();
        r.todas_poses.push(Pose::default());
        r.todas_poses.extend_from_slice(&scene.poses);
        r.todas_poses.extend_from_slice(&r.poses);
        let (novo, bytes) = self
            .poses_buf
            .write(&dev, &fila, bytemuck::cast_slice(&r.todas_poses));
        stats.uploaded_pose_bytes = bytes;
        let marcas = bytemuck::cast_slice(&self.modelos.marcadas.celulas);
        let (outro, _) = self.marcas_buf.write(&dev, &fila, marcas);
        let novo = novo || outro;
        self.bases_buf
            .write(&dev, &fila, bytemuck::cast_slice(&r.bases));
        // os buffers do solver giram num rodízio: o grupo segue o par do quadro
        let buffers = scene
            .posicoes
            .as_ref()
            .filter(|_| solver)
            .map(|p| (p.anterior.buffer.clone(), p.atual.buffer.clone()));
        if novo || self.solver != buffers {
            self.solver = buffers;
            self.refazer_grupos();
        }
        self.opaque_buf
            .write(&dev, &fila, bytemuck::cast_slice(&r.particulas.opaque));
        let marcas: Vec<super::types::MarcaInstancia> = scene
            .marcas
            .iter()
            .filter(|m| {
                let r = m.m.x_axis.length().max(m.m.y_axis.length()) * 0.8;
                !heat && tronco.ve_esfera(m.m.w_axis.truncate(), r)
            })
            .map(super::types::MarcaInstancia::nova)
            .collect();
        self.marca_buf
            .write(&dev, &fila, bytemuck::cast_slice(&marcas));
        let marcas = marcas.len() as u32;
        self.gas_buf
            .write(&dev, &fila, bytemuck::cast_slice(&r.gas));
        self.contorno_buf
            .write(&dev, &fila, bytemuck::cast_slice(&r.particulas.contorno));
        self.sprite_buf
            .write(&dev, &fila, bytemuck::cast_slice(&r.sprites));
        let lines = prepare::build_lines(scene, self.debug_view, camera);
        stats.lines = lines.len();
        self.line_buf
            .write(&dev, &fila, bytemuck::cast_slice(&lines));
        let icones: Vec<IconeInstance> = scene
            .icones
            .iter()
            .filter(|i| i.posicao.is_finite())
            .map(|i| IconeInstance {
                pos_lado: i.posicao.extend(i.lado_px).to_array(),
                cor: i.cor,
                forma: [i.forma.code(), f32::from(i.destaque.code()), 0.0, 0.0],
            })
            .collect();
        self.icone_buf
            .write(&dev, &fila, bytemuck::cast_slice(&icones));
        self.ordem_buf
            .write(&dev, &fila, bytemuck::cast_slice(&r.ordem_emissor));
        self.enviar_emissores(r);

        let rain = scene.environment.rain.clamp(0.0, 1.0);
        let chuva = if dim3 && !heat && rain > 0.01 {
            (settings.rain_streaks as f32 * rain) as u32
        } else {
            0
        };
        stats.rain_streaks = chuva;

        etapas.fim("envio de buffers");
        // ------------------------------------------------------------ uniforms
        if self.luzes.quantas > 0 {
            fila.write_buffer(&self.luzes_buf, 0, bytemuck::bytes_of(&*self.luzes.uniform));
            fila.write_buffer(
                &self.celulas_buf,
                0,
                bytemuck::cast_slice(&self.luzes.celulas),
            );
        }
        let params = FrameParams {
            width: w,
            height: h,
            dim: scene.dim,
            heatmap: heat,
            shadows: !cascatas.is_empty(),
            shadow_pass: false,
            pcf_radius: settings.shadow_pcf_radius,
            shadow_map_size: self.shadow.size,
            local_shadow_size: self.shadow_local.size,
            luzes: self.luzes.quantas,
            solver,
            gas_octaves: settings.gas_noise_octaves,
            cloud_octaves: settings.cloud_octaves,
            samples: settings.msaa_samples,
            gas_soft: settings.gas_soft,
            alcance,
        };
        let fu = prepare::frame_uniform(
            view,
            proj,
            olho,
            camera.projection.ortho_weight(),
            &cascatas,
            &sky,
            scene,
            &params,
        );
        fila.write_buffer(&self.camera.buf, 0, bytemuck::bytes_of(&fu));
        let sp = FrameParams {
            shadow_pass: true,
            shadows: false,
            luzes: 0,
            ..params
        };
        let faces = std::mem::take(&mut self.luzes.faces);
        for (k, v) in cascatas.iter().chain(&faces).enumerate() {
            if k == self.vistas_sombra.len() {
                let buf =
                    uniform_buffer(&dev, "render: frame da sombra", size_of::<FrameUniform>());
                let grupo = self.grupo(&buf, false);
                self.vistas_sombra.push(VistaGpu { buf, grupo });
            }
            let orto = if k < cascatas.len() { 1.0 } else { 0.0 };
            let su = prepare::frame_uniform(v.view, v.proj, olho, orto, &[], &sky, scene, &sp);
            fila.write_buffer(&self.vistas_sombra[k].buf, 0, bytemuck::bytes_of(&su));
        }
        self.luzes.faces = faces;
        if let (Some(v), Some(_)) = (&vista_teto, &lista_teto) {
            if self.vista_teto.is_none() {
                let buf = uniform_buffer(&dev, "render: frame do teto", size_of::<FrameUniform>());
                let grupo = self.grupo(&buf, false);
                self.vista_teto = Some(VistaGpu { buf, grupo });
            }
            let su = prepare::frame_uniform(v.view, v.proj, olho, 1.0, &[], &sky, scene, &sp);
            if let Some(t) = &self.vista_teto {
                fila.write_buffer(&t.buf, 0, bytemuck::bytes_of(&su));
            }
        }

        let terreno = self
            .terrain
            .as_ref()
            .map(|t| t.visiveis(&tronco))
            .unwrap_or_default();
        stats.terrain_triangles = terreno.iter().map(|f| f.len() / 3).sum();
        let conta = |l: &ListaSombra| {
            l.terreno.len()
                + l.objetos.len()
                + l.modelos.len()
                + usize::from(!l.particulas.is_empty())
        };
        stats.draw_calls = terreno.len()
            + chamadas_opacas.len()
            + modelos.len()
            + transparentes.len()
            + usize::from(stats.opaque_particles > 0)
            + sombras_sol.iter().map(conta).sum::<usize>()
            + sombras_luzes.iter().flatten().map(conta).sum::<usize>();
        let horizonte = self
            .horizonte
            .as_ref()
            .map(|t| t.visiveis(&tronco))
            .unwrap_or_default();
        if dim3 {
            let folhas = (scene.gramado.as_ref()).map_or([0.0; 2], |g| [g.alcance, g.cheio]);
            self.memoria
                .enviar(&self.queue, &scene.memoria, folhas, olho);
        }
        let gramado = self.gramado.preparar(
            &self.device,
            scene.gramado.as_ref().filter(|_| dim3 && !heat),
            olho,
            &tronco,
        );
        Quadro {
            terreno,
            horizonte,
            objetos: chamadas_opacas,
            gramado,
            modelos,
            sombras_sol,
            teto: lista_teto,
            sombras_luzes,
            transparentes,
            marcas,
            contorno,
            particulas: r.particulas.vistas(),
            linhas: lines.len() as u32,
            icones: icones.len() as u32,
            chuva,
            tem_chama: stats.flames > 0,
            bloom: !heat && scene.post.bloom_intensity > 0.0,
            dimensao3: dim3 && !heat,
            // o print é um quadro só; o mapa de calor precisa das cores exatas
            temporal: self.temporal.preparar(
                &self.queue,
                (!esperar || self.sequencia) && !heat && settings.msaa_samples > 1,
                proj * view,
                (w, h),
                if scene.post.auto_exposure && dim3 {
                    sky.exposure
                } else {
                    1.0
                },
            ),
        }
    }

    /// Janela do chão molhado e, quando preciso, a lista da vista de cima: refeita se a câmera saiu do lugar ou,
    /// no máximo a cada seis quadros, se a cena mudou.
    #[allow(clippy::too_many_arguments)]
    fn montar_teto(
        &mut self,
        scene: &RenderScene,
        olho: Vec3,
        objetos: &[crate::scene::ObjetoCena],
        desvio: u32,
        r: &mut Rascunho,
        stats: &FrameStats,
        esperar: bool,
    ) -> (Option<VistaSombra>, Option<ListaSombra>) {
        let ini = std::mem::offset_of!(luzes::LuzesUniform, molhado) as u64;
        self.teto_velho |= stats.uploaded_meshes > 0 || stats.uploaded_pose_bytes > 0;
        let janela = scene.molhado.as_ref().filter(|_| scene.dim == Dim::D3);
        let u = &mut self.luzes.uniform.molhado;
        let em_uso = u.janela[3] > 0.0;
        let Some(m) = janela else {
            if em_uso {
                u.janela[3] = 0.0;
                self.queue
                    .write_buffer(&self.luzes_buf, ini, bytemuck::bytes_of(u));
            }
            return (None, None);
        };
        let v = sombras::teto(olho, self.shadow.size);
        for (a, (b, c)) in u.valores.iter_mut().zip(m.valores.iter().zip(&m.chove)) {
            *a = (c.clamp(0.0, 1.0) * 64.0).floor() + b.clamp(0.0, 0.999);
        }
        u.janela = [m.origem.x, m.origem.y, m.lado, 1.0];
        u.teto = v.view_proj().to_cols_array_2d();
        self.queue
            .write_buffer(&self.luzes_buf, ini, bytemuck::bytes_of(u));
        // tudo seco e sem chuva: ninguém consulta o mapa
        if scene.environment.rain <= 0.0 && m.valores.iter().all(|x| *x < 0.004) {
            self.teto_pronto = None;
            return (None, None);
        }
        let lugar = (olho / 4.0).round().as_ivec3().to_array();
        let refaz = esperar
            || self.teto_pronto != Some(lugar)
            || (self.teto_velho && self.quadro.is_multiple_of(6));
        if !refaz {
            return (None, None);
        }
        (self.teto_pronto, self.teto_velho) = (Some(lugar), false);
        let mut l = self.lista_sombra(&v, olho, objetos, desvio, r, 0..0);
        // o chão não é teto de si mesmo, e quem anda na chuva não deixa mancha seca
        l.terreno.clear();
        let t = Tronco::da_luz(v.view_proj());
        r.ordem_modelos.clear();
        r.ordem_modelos.extend(
            r.parcelas
                .iter()
                .filter(|x| x.sombra && !x.pele && t.ve(&x.limites))
                .map(|x| (x.chave, x.pose)),
        );
        l.modelos = modelos::juntar(&mut r.ordem_modelos, &mut r.bases);
        (Some(v), Some(l))
    }

    fn lista_sombra(
        &self,
        v: &VistaSombra,
        olho: Vec3,
        objetos: &[crate::scene::ObjetoCena],
        desvio: u32,
        r: &mut Rascunho,
        particulas: Range<u32>,
    ) -> ListaSombra {
        let t = Tronco::da_luz(v.view_proj());
        let objetos = malhas::juntar(
            objetos,
            desvio,
            // capim fino: a sombra dele só cintilaria
            |o| {
                t.ve(&o.limites)
                    && !e_grama(o)
                    && !(e_arbusto(o) && sem_sombra(v, olho, &o.limites))
            },
            &mut r.bases,
            &mut r.ordem,
        );
        r.ordem_modelos.clear();
        r.ordem_modelos.extend(
            r.parcelas
                .iter()
                .filter(|x| x.sombra && t.ve(&x.limites))
                .map(|x| (x.chave, x.pose)),
        );
        ListaSombra {
            terreno: self
                .terrain
                .as_ref()
                .map(|g| g.visiveis(&t))
                .unwrap_or_default(),
            objetos,
            modelos: modelos::juntar(&mut r.ordem_modelos, &mut r.bases),
            particulas,
        }
    }

    /// Passo dos blocos de emissor no buffer (alinhamento de deslocamento dinâmico).
    fn passo_emissor(&self) -> usize {
        let a = self.device.limits().min_uniform_buffer_offset_alignment as usize;
        size_of::<EmissorUniform>().next_multiple_of(a.max(16))
    }

    fn enviar_emissores(&mut self, r: &mut Rascunho) {
        if self.quadro.is_multiple_of(64) {
            // solta os grupos de imagens que já saíram do cache
            self.grupos_emissor.clear();
        }
        if r.lotes_emissor.is_empty() {
            return;
        }
        let passo = self.passo_emissor();
        r.bytes_emissor.clear();
        r.bytes_emissor.resize(passo * r.lotes_emissor.len(), 0);
        for (k, (u, _)) in r.lotes_emissor.iter().enumerate() {
            r.bytes_emissor[k * passo..k * passo + size_of::<EmissorUniform>()]
                .copy_from_slice(bytemuck::bytes_of(u));
        }
        if self
            .emissor_buf
            .write(&self.device, &self.queue, &r.bytes_emissor)
        {
            self.grupos_emissor.clear();
        }
        for (_, imagem) in &r.lotes_emissor {
            if self.grupos_emissor.contains_key(imagem) {
                continue;
            }
            let (view, modo) = self
                .imagens
                .vista(*imagem)
                .unwrap_or((self.modelos.branca(), texturas::ModoAmostra::REPETIR));
            let g = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("render: emissor"),
                layout: &self.layouts.emissor,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &self.emissor_buf.buffer,
                            offset: 0,
                            size: wgpu::BufferSize::new(size_of::<EmissorUniform>() as u64),
                        }),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(self.amostradores.de(modo)),
                    },
                ],
            });
            self.grupos_emissor.insert(*imagem, g);
        }
    }

    /// Uniforms do pós-processamento.
    fn enviar_pos(
        &self,
        scene: &RenderScene,
        q: &Quadro,
        settings: &QualitySettings,
        modo_saida: f32,
        escala: f32,
    ) {
        let post = &scene.post;
        let ev = 2f32.powf(post.exposure_ev);
        let exposure = if post.auto_exposure && q.dimensao3 {
            ceu(scene).exposure * ev
        } else {
            ev
        };
        let sim = |b: bool| if b { 1.0 } else { 0.0 };
        let pu = PostUniform {
            a: [
                exposure,
                if q.bloom { post.bloom_intensity } else { 0.0 },
                post.contrast,
                post.saturation,
            ],
            b: [
                post.temperature.clamp(-1.0, 1.0),
                if scene.dim == Dim::D3 {
                    post.vignette
                } else {
                    0.0
                },
                sim(q.dimensao3),
                modo_saida,
            ],
            d: [
                // do crepúsculo (−2°) à noite (−10°)
                if q.dimensao3 {
                    ((-2f32.to_radians() - ceu(scene).sun_elevation) / 8f32.to_radians())
                        .clamp(0.0, 1.0)
                } else {
                    0.0
                },
                0.0,
                0.0,
                0.0,
            ],
            c: [
                sim(q.linhas + q.icones > 0),
                1.0 / 255.0,
                sim(q.contorno.is_some()),
                sim(escala < 0.999),
            ],
        };
        self.queue
            .write_buffer(&self.post_buf, 0, bytemuck::bytes_of(&pu));
        let limiar = post.bloom_threshold / exposure.max(1e-3);
        let bu = BloomUniform {
            params: [limiar, limiar * 0.5, sim(settings.bloom_hq), 1.0],
        };
        self.queue
            .write_buffer(&self.bloom_buf, 0, bytemuck::bytes_of(&bu));
    }

    fn carimbar(&self, encoder: &mut wgpu::CommandEncoder, k: u32) {
        if let Some(t) = &self.tempo_gpu {
            t.carimbar(encoder, k);
        }
    }

    /// Troncos e copas das chamadas: o primeiro pipeline é do tronco, os outros passam a copa em ordem.
    fn desenhar_arvores(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        chamadas: &[Chamada],
        pipelines: &[wgpu::RenderPipeline],
        fracao: f32,
    ) {
        let Some(grupo) = self.arvores.grupo() else {
            return;
        };
        for (parte, p) in [Parte::Tronco, Parte::Copa, Parte::Copa]
            .into_iter()
            .zip(pipelines)
        {
            if chamadas.iter().any(|c| c.parte == parte) {
                pass.set_pipeline(p);
                pass.set_bind_group(1, grupo, &[]);
                self.malhas.desenhar(
                    pass,
                    &self.bases_buf.gpu.buffer,
                    chamadas,
                    parte,
                    if parte == Parte::Copa { fracao } else { 1.0 },
                );
            }
        }
    }

    fn desenhar_modelos<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'_>,
        chamadas: &[ChamadaModelo],
        pipeline: impl Fn(ChaveParte) -> (usize, &'a wgpu::RenderPipeline),
    ) {
        let mut atual = None;
        if !chamadas.is_empty() {
            pass.set_vertex_buffer(1, self.bases_buf.gpu.buffer.slice(..));
        }
        for c in chamadas {
            let (id, p) = pipeline(c.chave);
            if atual != Some(id) {
                pass.set_pipeline(p);
                atual = Some(id);
            }
            self.modelos.desenhar(pass, c);
        }
    }

    fn gravar_sombra(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        alvo: &wgpu::TextureView,
        vista: &VistaGpu,
        l: &ListaSombra,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("render: sombra"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: alvo,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_bind_group(0, &vista.grupo, &[]);
        let bases = &self.bases_buf.gpu.buffer;
        pass.set_pipeline(&self.fixos.mesh_shadow);
        if let Some(t) = &self.terrain {
            t.desenhar(&mut pass, bases, &l.terreno);
        }
        self.malhas
            .desenhar(&mut pass, bases, &l.objetos, Parte::Comum, 1.0);
        self.desenhar_arvores(
            &mut pass,
            &l.objetos,
            &self.fixos.arvore_shadow,
            FRACAO_NA_SOMBRA,
        );
        self.desenhar_modelos(&mut pass, &l.modelos, |k| {
            let i = usize::from(k.modo > 0);
            (i, &self.fixos.modelo_shadow[i])
        });
        if !l.particulas.is_empty() {
            pass.set_pipeline(&self.fixos.particles_shadow);
            pass.set_vertex_buffer(0, self.opaque_buf.gpu.buffer.slice(..));
            pass.draw(0..6, l.particulas.clone());
        }
    }

    /// Grava os mapas de sombra.
    fn gravar_sombras(&self, encoder: &mut wgpu::CommandEncoder, q: &Quadro) {
        self.carimbar(encoder, 0);
        if let Some(a) = &self.alturas {
            a.gravar(encoder);
        }
        self.carimbar(encoder, 1);
        if let (Some(l), Some(v), Some(alvo)) =
            (&q.teto, &self.vista_teto, self.shadow.camadas.last())
        {
            self.gravar_sombra(encoder, alvo, v, l);
        }
        let alvos = self
            .shadow
            .camadas
            .iter()
            .take(q.sombras_sol.len())
            .chain(&self.shadow_local.camadas);
        let listas = q
            .sombras_sol
            .iter()
            .map(Some)
            .chain(q.sombras_luzes.iter().map(Option::as_ref));
        for ((alvo, vista), l) in alvos.zip(&self.vistas_sombra).zip(listas) {
            if let Some(l) = l {
                self.gravar_sombra(encoder, alvo, vista, l);
            }
        }
        self.carimbar(encoder, 2);
    }

    /// Grava os passes da cena.
    #[allow(clippy::too_many_lines)]
    fn gravar_cena(&self, encoder: &mut wgpu::CommandEncoder, q: &Quadro) {
        let Some(tg) = self.targets.first() else {
            return;
        };
        let pl = &self.pipelines[self.ativo];
        let bases = &self.bases_buf.gpu.buffer;

        let (hdr_view, hdr_resolve) = tg.hdr_attachment();
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("render: cena opaca"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: hdr_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &tg.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_bind_group(0, &self.camera.grupo, &[]);
            pass.set_pipeline(&pl.mesh);
            self.malhas
                .desenhar(&mut pass, bases, &q.objetos, Parte::Comum, 1.0);
            self.desenhar_arvores(&mut pass, &q.objetos, &pl.arvore, 1.0);
            self.desenhar_modelos(&mut pass, &q.modelos, |k| {
                let (m, l) = (k.modo.min(1) as usize, k.lados.min(1) as usize);
                (m * 2 + l, &pl.modelo[m][l])
            });
            if !q.particulas.is_empty() {
                pass.set_pipeline(&pl.particles);
                pass.set_vertex_buffer(0, self.opaque_buf.gpu.buffer.slice(..));
                pass.draw(0..6, q.particulas.clone());
            }
            if !q.gramado.is_empty() {
                pass.set_pipeline(&pl.gramado);
                self.gramado.desenhar(&mut pass, &q.gramado);
            }
            // o terreno costuma ficar atrás do resto: por último, o teste de profundidade poupa
            if let Some(t) = &self.terrain {
                pass.set_pipeline(&pl.mesh);
                t.desenhar(&mut pass, bases, &q.terreno);
            }
            if let Some(t) = &self.horizonte {
                pass.set_pipeline(&pl.mesh);
                t.desenhar(&mut pass, bases, &q.horizonte);
            }
            pass.set_pipeline(&pl.sky);
            pass.draw(0..3, 0..1);
        }
        self.carimbar(encoder, 3);
        if let Some(c) = (self.chamas.as_ref()).filter(|_| q.tem_chama) {
            c.gravar_ar(encoder);
        }
        self.carimbar(encoder, 4);
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("render: cena transparente"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: hdr_view,
                    depth_slice: None,
                    resolve_target: hdr_resolve,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &tg.depth,
                    depth_ops: None,
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_bind_group(0, &self.camera.grupo, &[]);
            let passo = self.passo_emissor() as u32;
            if q.marcas > 0 {
                pass.set_pipeline(&pl.marcas);
                pass.set_bind_group(1, &tg.scene_depth, &[]);
                pass.set_vertex_buffer(0, self.marca_buf.buffer.slice(..));
                pass.draw(0..36, 0..q.marcas);
            }
            for t in &q.transparentes {
                match t {
                    Transparente::Agua(rev) => {
                        pass.set_pipeline(&pl.water);
                        pass.set_bind_group(1, &tg.scene_depth, &[]);
                        let alturas = self.alturas.as_ref().map(Alturas::para_o_desenho);
                        pass.set_bind_group(2, alturas.unwrap_or(&self.sem_alturas), &[]);
                        self.agua_gpu.desenhar(&mut pass, *rev);
                    }
                    Transparente::Gas(faixa) => {
                        pass.set_pipeline(&pl.gas);
                        pass.set_bind_group(1, &tg.scene_depth, &[]);
                        pass.set_vertex_buffer(0, self.gas_buf.buffer.slice(..));
                        pass.draw(0..6, faixa.clone());
                    }
                    Transparente::Modelo(c) => {
                        self.desenhar_modelos(&mut pass, std::slice::from_ref(c), |k| {
                            let l = k.lados.min(1) as usize;
                            (l, &pl.modelo[2][l])
                        });
                    }
                    Transparente::Sprites(imagem, faixa) => {
                        if let Some(g) = self.imagens.grupo(*imagem) {
                            pass.set_pipeline(&pl.sprite);
                            pass.set_bind_group(1, g, &[]);
                            pass.set_vertex_buffer(0, self.sprite_buf.buffer.slice(..));
                            pass.draw(0..6, faixa.clone());
                        }
                    }
                    Transparente::Emissor(imagem, k, faixa) => {
                        if let Some(g) = self.grupos_emissor.get(imagem) {
                            pass.set_pipeline(&pl.emissor);
                            pass.set_bind_group(1, g, &[k * passo]);
                            pass.set_vertex_buffer(0, self.ordem_buf.buffer.slice(..));
                            pass.draw(0..6, faixa.clone());
                        }
                    }
                    Transparente::Chama(k) => {
                        if let Some(c) = &self.chamas {
                            pass.set_pipeline(&pl.chama);
                            pass.set_bind_group(1, &tg.scene_depth, &[]);
                            pass.set_bind_group(2, c.grupo(), &[]);
                            pass.draw(0..36, *k..*k + 1);
                            let n = c.fagulhas.get(*k as usize).copied().unwrap_or(0);
                            if n > 0 {
                                pass.set_pipeline(&pl.fagulha);
                                let ini = *k * chamas::FAGULHAS;
                                pass.draw(0..6, ini..ini + n);
                            }
                        }
                    }
                }
            }
            if q.chuva > 0 {
                pass.set_pipeline(&pl.rain);
                pass.set_bind_group(1, &tg.scene_depth, &[]);
                pass.draw(0..6, 0..q.chuva);
            }
        }
        self.carimbar(encoder, 5);
    }

    /// Grava contorno, camadas, bloom e composição.
    fn gravar_pos(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        q: &Quadro,
        target: &wgpu::TextureView,
        composite_idx: usize,
    ) {
        let Some(tg) = self.targets.first() else {
            return;
        };
        let pl = &self.pipelines[self.ativo];
        if let Some(lado) = q.temporal {
            tg.acumular(encoder, &pl.temporal, lado);
        }
        self.carimbar(encoder, 6);
        if let Some(c) = &q.contorno {
            self.gravar_contorno(encoder, &tg.mascara, c);
        }
        if q.linhas + q.icones > 0 {
            let (ov_view, ov_resolve) = tg.overlay_attachment();
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("render: camada de depuração"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: ov_view,
                    depth_slice: None,
                    resolve_target: ov_resolve,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &tg.depth,
                    depth_ops: None,
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_bind_group(0, &self.camera.grupo, &[]);
            if q.linhas > 0 {
                pass.set_vertex_buffer(0, self.line_buf.buffer.slice(..));
                pass.set_pipeline(&pl.line_ghost);
                pass.draw(0..6, 0..q.linhas);
                pass.set_pipeline(&pl.line);
                pass.draw(0..6, 0..q.linhas);
            }
            if q.icones > 0 {
                pass.set_pipeline(&pl.icones);
                pass.set_vertex_buffer(0, self.icone_buf.buffer.slice(..));
                pass.draw(0..6, 0..q.icones);
            }
        }
        self.carimbar(encoder, 7);
        self.gravar_bloom(encoder, tg, q.bloom);
        self.carimbar(encoder, 8);
        fullscreen_pass(
            encoder,
            "render: composição",
            target,
            &self.composites[composite_idx].1,
            &tg.composite,
            true,
        );
        self.carimbar(encoder, 9);
    }

    fn gravar_contorno(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        alvo: &wgpu::TextureView,
        c: &Contorno,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("render: contorno"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: alvo,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_bind_group(0, &self.camera.grupo, &[]);
        if c.particulas > 0 {
            pass.set_pipeline(&self.fixos.particles_mascara);
            pass.set_vertex_buffer(0, self.contorno_buf.buffer.slice(..));
            pass.draw(0..6, 0..c.particulas);
        }
        pass.set_pipeline(&self.fixos.mesh_mascara);
        self.malhas.desenhar(
            &mut pass,
            &self.bases_buf.gpu.buffer,
            &c.objetos,
            Parte::Comum,
            1.0,
        );
        self.desenhar_arvores(&mut pass, &c.objetos, &self.fixos.arvore_mascara, 1.0);
        self.desenhar_modelos(&mut pass, &c.modelos, |_| (0, &self.fixos.modelo_mascara));
        for (imagem, k) in &c.sprites {
            if let Some(g) = self.imagens.grupo(*imagem) {
                pass.set_pipeline(&self.fixos.sprite_mascara);
                pass.set_bind_group(1, g, &[]);
                pass.set_vertex_buffer(0, self.sprite_buf.buffer.slice(..));
                pass.draw(0..6, *k..*k + 1);
            }
        }
    }

    fn gravar_bloom(&self, encoder: &mut wgpu::CommandEncoder, tg: &Targets, ligado: bool) {
        if !ligado {
            // a intensidade zero já o tira da composição, mas a textura precisa estar definida
            let _ = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("render: bloom vazio"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &tg.bloom_mips[0],
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            return;
        }
        let niveis = tg.bloom_mips.len();
        fullscreen_pass(
            encoder,
            "render: bloom prefiltro",
            &tg.bloom_mips[0],
            &self.layouts.bloom_prefilter,
            &tg.bloom_from_hdr,
            true,
        );
        for i in 1..niveis {
            fullscreen_pass(
                encoder,
                "render: bloom redução",
                &tg.bloom_mips[i],
                &self.layouts.bloom_down,
                &tg.bloom_read[i - 1],
                true,
            );
        }
        for i in (0..niveis.saturating_sub(1)).rev() {
            fullscreen_pass(
                encoder,
                "render: bloom ampliação",
                &tg.bloom_mips[i],
                &self.layouts.bloom_up,
                &tg.bloom_read[i + 1],
                false,
            );
        }
    }
}

/// Profundidade 1 no plano próximo e 0 no distante: com ponto flutuante a precisão fica quase igual
/// de 5 cm a quilômetros, e superfícies próximas ao longe não disputam.
fn inverter_profundidade(p: glam::Mat4) -> glam::Mat4 {
    let mut t = p.transpose();
    t.z_axis = t.w_axis - t.z_axis;
    t.transpose()
}

/// Caule ou folhagem de arbusto.
fn e_arbusto(o: &crate::scene::ObjetoCena) -> bool {
    let v = o.malha.vertices().first();
    match Parte::de(&o.malha) {
        Parte::Copa => {
            v.is_some_and(|v| v.params[3] > super::arvores::CAMADA_ARBUSTOS as f32 - 0.5)
        }
        Parte::Tronco => v.is_some_and(|v| v.params[1] > 0.5),
        Parte::Comum => false,
    }
}

/// O arbusto não deixa sombra nesta cascata: ou ele está tão antes dela que a sombra não chega lá, ou longe demais
/// para a mancha aparecer (`SOMBRA_DO_ARBUSTO_ATE` em `arvore.wgsl` a encolhe até lá).
fn sem_sombra(v: &VistaSombra, olho: Vec3, b: &Aabb) -> bool {
    /// Comprimento da sombra de um arbusto de 3 m com o sol baixo, m.
    const SOMBRA_M: f32 = 9.0;
    const ATE_M: f32 = 48.0;
    let longe = (b.min - olho).abs().max((b.max - olho).abs()).length();
    v.ini > longe + SOMBRA_M || distancia(olho, b) > ATE_M
}

fn e_grama(o: &crate::scene::ObjetoCena) -> bool {
    o.malha
        .vertices()
        .first()
        .is_some_and(|v| v.params[3] == crate::scene::Finish::Grama.code())
}

/// Céu do quadro, com o sol da cena quando ela traz um.
fn ceu(scene: &RenderScene) -> SkyState {
    let mut sky = SkyState::compute(&scene.environment);
    if let Some(s) = &scene.sol {
        match s.direcao.map(Vec3::normalize_or_zero) {
            Some(d) if d != Vec3::ZERO => {
                sky.light_dir = d;
                sky.light_radiance = s.cor * 3.2;
                sky.espalhada = 0.0;
            }
            _ => {
                sky.light_radiance *= s.cor;
                sky.sun_radiance *= s.cor;
            }
        }
    }
    sky
}

/// Superfície de líquido pronta no formato dos blocos de água.
fn superficie_liquida(m: &SurfaceMesh) -> Option<Arc<MalhaAgua>> {
    let SurfaceStyle::Liquido { tint, absorption } = m.style else {
        return None;
    };
    let t = [tint[0], tint[1], tint[2], absorption.max(0.0)];
    let v = m
        .vertices
        .iter()
        .map(|v| VerticeAgua {
            position: v.position,
            normal: v.normal,
            tint: t,
            densidade: 0.0,
            espuma: 0.0,
            finura: 0.0,
            amarra: [0.0; 4],
        })
        .collect();
    MalhaAgua::nova(v, prepare::indices_de(m))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profundidade_invertida_vai_de_um_a_zero() {
        let p = inverter_profundidade(crate::Projection::default().matrix(1.5));
        let z = |d: f32| p.project_point3(Vec3::NEG_Z * d).z;
        assert!((z(0.05) - 1.0).abs() < 1e-5 && z(2000.0).abs() < 1e-6);
        // 5 mm a 500 m ainda são profundidades diferentes
        assert!(z(500.0) > z(500.005));
    }
}
