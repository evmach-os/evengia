//! Buffers de amostras: carregamento de WAV e OGG Vorbis (pela assinatura do arquivo),
//! reamostragem, gravação e cache.

use crate::decodificar::{self, LIMITE_DECODIFICADO, conferir_taxa};
use crate::erro::AudioError;
use sim_core::DetRng;
use std::collections::BTreeMap;
use std::f64::consts::PI;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

/// Buffer de amostras em `f32` (faixa nominal -1..1), intercaladas, mono ou estéreo.
#[derive(Clone, Debug, PartialEq)]
pub struct SampleBuffer {
    taxa: u32,
    canais: u16,
    dados: Vec<f32>,
}

/// Formato de amostra ao gravar WAV.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FormatoWav {
    /// PCM inteiro de 16 bits (com dither triangular determinístico).
    #[default]
    Pcm16,
    /// PCM inteiro de 24 bits.
    Pcm24,
    /// Ponto flutuante de 32 bits.
    Float32,
}

impl SampleBuffer {
    /// Novo buffer. `canais` deve ser 1 ou 2 e `dados.len()` múltiplo de `canais`.
    pub fn novo(taxa: u32, canais: u16, dados: Vec<f32>) -> Result<Self, AudioError> {
        if taxa == 0 {
            return Err(AudioError::BufferInvalido("taxa de amostragem zero".into()));
        }
        if !(1..=2).contains(&canais) {
            return Err(AudioError::BufferInvalido(format!(
                "{canais} canais (o mixer aceita 1 ou 2)"
            )));
        }
        if !dados.len().is_multiple_of(canais as usize) {
            return Err(AudioError::BufferInvalido(format!(
                "{} amostras não formam quadros completos de {canais} canais",
                dados.len()
            )));
        }
        Ok(Self {
            taxa,
            canais,
            dados,
        })
    }

    /// Buffer mono.
    pub fn mono(taxa: u32, dados: Vec<f32>) -> Result<Self, AudioError> {
        Self::novo(taxa, 1, dados)
    }

    /// Buffer estéreo a partir de amostras intercaladas (E, D, E, D...).
    pub fn estereo(taxa: u32, intercalado: Vec<f32>) -> Result<Self, AudioError> {
        Self::novo(taxa, 2, intercalado)
    }

    /// Buffer estéreo a partir de canais separados (devem ter o mesmo tamanho).
    pub fn estereo_de_canais(taxa: u32, l: &[f32], r: &[f32]) -> Result<Self, AudioError> {
        if l.len() != r.len() {
            return Err(AudioError::BufferInvalido(format!(
                "canais com tamanhos diferentes ({} e {})",
                l.len(),
                r.len()
            )));
        }
        let mut dados = Vec::with_capacity(l.len() * 2);
        for (a, b) in l.iter().zip(r) {
            dados.push(*a);
            dados.push(*b);
        }
        Self::novo(taxa, 2, dados)
    }

    /// Taxa de amostragem, Hz.
    pub fn taxa(&self) -> u32 {
        self.taxa
    }

    /// Número de canais (1 ou 2).
    pub fn canais(&self) -> u16 {
        self.canais
    }

    /// Amostras intercaladas.
    pub fn dados(&self) -> &[f32] {
        &self.dados
    }

    /// Número de quadros (amostras por canal).
    pub fn quadros(&self) -> usize {
        self.dados.len() / self.canais as usize
    }

    /// Duração, s.
    pub fn duracao_s(&self) -> f32 {
        self.quadros() as f32 / self.taxa as f32
    }

    /// Tamanho em bytes das amostras.
    pub fn bytes(&self) -> usize {
        self.dados.len() * std::mem::size_of::<f32>()
    }

    /// Quadro `i` como (esquerdo, direito); mono repete a amostra nos dois lados.
    #[inline]
    pub fn quadro(&self, i: usize) -> (f32, f32) {
        if self.canais == 1 {
            let s = self.dados[i];
            (s, s)
        } else {
            (self.dados[2 * i], self.dados[2 * i + 1])
        }
    }

    /// Quadro `i` somado para mono (média dos canais).
    #[inline]
    pub fn quadro_mono(&self, i: usize) -> f32 {
        if self.canais == 1 {
            self.dados[i]
        } else {
            0.5 * (self.dados[2 * i] + self.dados[2 * i + 1])
        }
    }

    /// Lê um arquivo de áudio do disco: WAV ou OGG Vorbis, reconhecido pelo conteúdo (a
    /// extensão não importa).
    pub fn carregar(caminho: impl AsRef<Path>) -> Result<Self, AudioError> {
        let caminho = caminho.as_ref();
        let io = |fonte| AudioError::Io {
            caminho: caminho.to_path_buf(),
            fonte,
        };
        let tamanho = std::fs::metadata(caminho).map_err(io)?.len();
        if tamanho > LIMITE_DECODIFICADO as u64 {
            return Err(decodificar::grande_demais(caminho));
        }
        let bytes = std::fs::read(caminho).map_err(io)?;
        decodificar::decodificar(&bytes, caminho, LIMITE_DECODIFICADO)
    }

    /// Decodifica um arquivo de áudio (WAV ou OGG Vorbis) já em memória; `nome` aparece nas
    /// mensagens de erro.
    pub fn decodificar(bytes: &[u8], nome: &str) -> Result<Self, AudioError> {
        decodificar::decodificar(bytes, Path::new(nome), LIMITE_DECODIFICADO)
    }

    /// Lê um WAV do disco (8/16/24/32 bits inteiros ou float 32; mono, estéreo ou mais canais —
    /// acima de dois, ficam os dois primeiros).
    pub fn carregar_wav(caminho: impl AsRef<Path>) -> Result<Self, AudioError> {
        let caminho = caminho.as_ref();
        let leitor = hound::WavReader::open(caminho).map_err(|fonte| AudioError::Wav {
            caminho: caminho.to_path_buf(),
            fonte,
        })?;
        Self::de_leitor(leitor, caminho)
    }

    /// Lê um WAV de qualquer fonte de bytes (`nome` aparece nas mensagens de erro).
    pub fn ler_wav<R: Read>(leitor: R, nome: &str) -> Result<Self, AudioError> {
        let caminho = PathBuf::from(nome);
        let leitor = hound::WavReader::new(leitor).map_err(|fonte| AudioError::Wav {
            caminho: caminho.clone(),
            fonte,
        })?;
        Self::de_leitor(leitor, &caminho)
    }

    fn de_leitor<R: Read>(
        mut leitor: hound::WavReader<R>,
        caminho: &Path,
    ) -> Result<Self, AudioError> {
        let spec = leitor.spec();
        let erro_wav = |fonte| AudioError::Wav {
            caminho: caminho.to_path_buf(),
            fonte,
        };
        conferir_taxa(spec.sample_rate).map_err(|detalhe| AudioError::FormatoWav {
            caminho: caminho.to_path_buf(),
            detalhe,
        })?;
        if leitor.len() as usize > LIMITE_DECODIFICADO / std::mem::size_of::<f32>() {
            return Err(decodificar::grande_demais(caminho));
        }
        let canais_origem = spec.channels.max(1) as usize;
        let brutos: Vec<f32> = match (spec.sample_format, spec.bits_per_sample) {
            (hound::SampleFormat::Float, 32) => leitor
                .samples::<f32>()
                .collect::<Result<Vec<_>, _>>()
                .map_err(erro_wav)?,
            (hound::SampleFormat::Int, 8) => leitor
                .samples::<i8>()
                .map(|s| s.map(|v| v as f32 / 128.0))
                .collect::<Result<Vec<_>, _>>()
                .map_err(erro_wav)?,
            (hound::SampleFormat::Int, 16) => leitor
                .samples::<i16>()
                .map(|s| s.map(|v| v as f32 / 32_768.0))
                .collect::<Result<Vec<_>, _>>()
                .map_err(erro_wav)?,
            (hound::SampleFormat::Int, bits @ (24 | 32)) => {
                let escala = 1.0 / (1u64 << (bits - 1)) as f64;
                leitor
                    .samples::<i32>()
                    .map(|s| s.map(|v| (v as f64 * escala) as f32))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(erro_wav)?
            }
            (formato, bits) => {
                return Err(AudioError::FormatoWav {
                    caminho: caminho.to_path_buf(),
                    detalhe: format!(
                        "{bits} bits {} (aceitos: inteiro 8/16/24/32, float 32)",
                        match formato {
                            hound::SampleFormat::Float => "float",
                            hound::SampleFormat::Int => "inteiro",
                        }
                    ),
                });
            }
        };
        let quadros = brutos.len() / canais_origem;
        let (canais, dados) = if canais_origem <= 2 {
            (canais_origem as u16, brutos)
        } else {
            let mut d = Vec::with_capacity(quadros * 2);
            for q in 0..quadros {
                d.push(brutos[q * canais_origem]);
                d.push(brutos[q * canais_origem + 1]);
            }
            (2, d)
        };
        if quadros == 0 {
            return Err(AudioError::FormatoWav {
                caminho: caminho.to_path_buf(),
                detalhe: "arquivo sem amostras".into(),
            });
        }
        Self::novo(spec.sample_rate, canais, dados)
    }

    /// Grava em WAV.
    pub fn salvar_wav(
        &self,
        caminho: impl AsRef<Path>,
        formato: FormatoWav,
    ) -> Result<(), AudioError> {
        salvar_wav(caminho, self.taxa, self.canais, &self.dados, formato)
    }

    /// Reamostra para `taxa_nova` (sinc com janela de Blackman, anti-aliasing ao reduzir).
    /// Com `ciclico`, o buffer é tratado como laço (as bordas se emendam sem estalo).
    pub fn reamostrar(&self, taxa_nova: u32, ciclico: bool) -> SampleBuffer {
        if taxa_nova == self.taxa || taxa_nova == 0 {
            return self.clone();
        }
        let dados = reamostrar(
            &self.dados,
            self.canais as usize,
            self.taxa,
            taxa_nova,
            ciclico,
        );
        SampleBuffer {
            taxa: taxa_nova,
            canais: self.canais,
            dados,
        }
    }

    /// Multiplica todas as amostras por `ganho`.
    pub fn aplicar_ganho(&mut self, ganho: f32) {
        for s in &mut self.dados {
            *s *= ganho;
        }
    }
}

/// Grava amostras intercaladas em WAV (`canais` 1 ou 2).
pub fn salvar_wav(
    caminho: impl AsRef<Path>,
    taxa: u32,
    canais: u16,
    dados: &[f32],
    formato: FormatoWav,
) -> Result<(), AudioError> {
    let caminho = caminho.as_ref();
    if let Some(pai) = caminho.parent()
        && !pai.as_os_str().is_empty()
    {
        std::fs::create_dir_all(pai).map_err(|fonte| AudioError::Io {
            caminho: pai.to_path_buf(),
            fonte,
        })?;
    }
    let (bits, fmt) = match formato {
        FormatoWav::Pcm16 => (16, hound::SampleFormat::Int),
        FormatoWav::Pcm24 => (24, hound::SampleFormat::Int),
        FormatoWav::Float32 => (32, hound::SampleFormat::Float),
    };
    let spec = hound::WavSpec {
        channels: canais,
        sample_rate: taxa,
        bits_per_sample: bits,
        sample_format: fmt,
    };
    let erro = |fonte| AudioError::GravarWav {
        caminho: caminho.to_path_buf(),
        fonte,
    };
    let mut w = hound::WavWriter::create(caminho, spec).map_err(erro)?;
    match formato {
        FormatoWav::Pcm16 => {
            let mut rng = DetRng::new(0x0D17_4E55);
            for &s in dados {
                // Dither triangular de 1 LSB.
                let d = (rng.next_f32() - rng.next_f32()) / 32_768.0;
                let v = ((s + d).clamp(-1.0, 1.0) * 32_767.0).round() as i16;
                w.write_sample(v).map_err(erro)?;
            }
        }
        FormatoWav::Pcm24 => {
            for &s in dados {
                let v = (s.clamp(-1.0, 1.0) as f64 * 8_388_607.0).round() as i32;
                w.write_sample(v).map_err(erro)?;
            }
        }
        FormatoWav::Float32 => {
            for &s in dados {
                w.write_sample(s).map_err(erro)?;
            }
        }
    }
    w.finalize().map_err(erro)
}

/// Meia largura do núcleo sinc, em cruzamentos por zero (na taxa mais baixa).
const ZEROS: usize = 24;
/// Resolução da tabela do núcleo por cruzamento (caminho genérico).
const RESOLUCAO: usize = 512;
/// Máximo de fases do banco polifásico (44,1 ↔ 48 kHz usa 147 ou 160; 22,05 → 48 kHz, 320).
const MAX_FASES: u64 = 4096;

fn mdc(a: u64, b: u64) -> u64 {
    if b == 0 { a } else { mdc(b, a % b) }
}

/// Núcleo sinc com janela de Blackman; `x` em amostras de entrada, zero fora de ±`meia`.
fn nucleo_sinc(x: f64, corte: f64, meia: f64) -> f64 {
    let ax = x.abs();
    if ax >= meia {
        return 0.0;
    }
    let s = if ax < 1e-12 {
        1.0
    } else {
        (PI * corte * ax).sin() / (PI * corte * ax)
    };
    let t = ax / meia;
    let w = 0.42 + 0.5 * (PI * t).cos() + 0.08 * (2.0 * PI * t).cos();
    s * w * corte
}

/// Soma ponderada de `largura` quadros a partir do quadro `inicio` (pode sair das bordas:
/// fora delas conta zero, ou dá a volta se `ciclico`).
#[inline]
fn acumular(
    dados: &[f32],
    canais: usize,
    quadros_in: usize,
    inicio: isize,
    pesos: impl Iterator<Item = f32>,
    ciclico: bool,
    acc: &mut [f32],
) {
    acc.fill(0.0);
    for (j, w) in pesos.enumerate() {
        let k = inicio + j as isize;
        let idx = if ciclico {
            k.rem_euclid(quadros_in as isize) as usize
        } else if k < 0 || k >= quadros_in as isize {
            continue;
        } else {
            k as usize
        };
        let base = idx * canais;
        for (c, a) in acc.iter_mut().enumerate() {
            *a += dados[base + c] * w;
        }
    }
}

/// Reamostra amostras intercaladas de `de` Hz para `para` Hz (sinc com janela de Blackman,
/// anti-aliasing ao reduzir a taxa). Razões racionais simples usam um banco polifásico
/// pré-calculado; as demais, uma tabela do núcleo com interpolação linear. Com `ciclico`, o
/// sinal é tratado como laço (as bordas se emendam).
pub fn reamostrar(dados: &[f32], canais: usize, de: u32, para: u32, ciclico: bool) -> Vec<f32> {
    let canais = canais.max(1);
    let quadros_in = dados.len() / canais;
    if quadros_in == 0 || de == para || de == 0 || para == 0 {
        return dados.to_vec();
    }
    let razao = para as f64 / de as f64;
    let quadros_out = ((quadros_in as f64) * razao).round().max(1.0) as usize;
    // Corte relativo ao Nyquist da entrada; ao reduzir a taxa, corta abaixo do novo Nyquist.
    let corte = razao.min(1.0) * 0.95;
    let meia = (ZEROS as f64 / corte).ceil() as isize;
    let largura = (2 * meia) as usize;
    let mut saida = vec![0.0f32; quadros_out * canais];
    let mut acc = vec![0.0f32; canais];

    let g = mdc(de as u64, para as u64);
    let (fases, passo) = (para as u64 / g, de as u64 / g);
    if fases <= MAX_FASES {
        // Banco polifásico: a posição fracionária de cada saída só assume `fases` valores.
        let nf = fases as usize;
        let mut banco = vec![0.0f32; nf * largura];
        for (p, linha) in banco.chunks_exact_mut(largura).enumerate() {
            let frac = p as f64 / fases as f64;
            for (j, w) in linha.iter_mut().enumerate() {
                let k = j as isize - (meia - 1);
                *w = nucleo_sinc(frac - k as f64, corte, meia as f64) as f32;
            }
        }
        for o in 0..quadros_out {
            let num = o as u64 * passo;
            let centro = (num / fases) as isize;
            let p = (num % fases) as usize;
            let pesos = &banco[p * largura..(p + 1) * largura];
            let inicio = centro - (meia - 1);
            let destino = &mut saida[o * canais..(o + 1) * canais];
            if inicio >= 0 && inicio as usize + largura <= quadros_in {
                let base = inicio as usize * canais;
                let janela = &dados[base..base + largura * canais];
                match canais {
                    1 => {
                        destino[0] = janela.iter().zip(pesos).map(|(x, w)| x * w).sum();
                    }
                    2 => {
                        let (pares, _) = janela.as_chunks::<2>();
                        let (mut a, mut b) = (0.0f32, 0.0f32);
                        for (q, w) in pares.iter().zip(pesos) {
                            a += q[0] * w;
                            b += q[1] * w;
                        }
                        destino[0] = a;
                        destino[1] = b;
                    }
                    _ => {
                        acc.fill(0.0);
                        for (q, w) in janela.chunks_exact(canais).zip(pesos) {
                            for (a, x) in acc.iter_mut().zip(q) {
                                *a += x * w;
                            }
                        }
                        destino.copy_from_slice(&acc);
                    }
                }
            } else {
                acumular(
                    dados,
                    canais,
                    quadros_in,
                    inicio,
                    pesos.iter().copied(),
                    ciclico,
                    &mut acc,
                );
                destino.copy_from_slice(&acc);
            }
        }
        return saida;
    }

    // Caminho genérico: tabela do núcleo em função da distância, com interpolação linear.
    let n_tab = meia as usize * RESOLUCAO + 2;
    let tabela: Vec<f32> = (0..n_tab)
        .map(|i| nucleo_sinc(i as f64 / RESOLUCAO as f64, corte, meia as f64) as f32)
        .collect();
    let nucleo = |x: f64| -> f32 {
        let ax = x.abs() * RESOLUCAO as f64;
        let i = ax as usize;
        if i + 1 >= tabela.len() {
            return 0.0;
        }
        let f = (ax - i as f64) as f32;
        tabela[i] + (tabela[i + 1] - tabela[i]) * f
    };
    for o in 0..quadros_out {
        let t = o as f64 / razao;
        let inicio = t.floor() as isize - (meia - 1);
        let pesos = (0..largura).map(|j| nucleo(t - (inicio + j as isize) as f64));
        acumular(dados, canais, quadros_in, inicio, pesos, ciclico, &mut acc);
        saida[o * canais..(o + 1) * canais].copy_from_slice(&acc);
    }
    saida
}

/// Cache de buffers já decodificados e reamostrados para a taxa de saída, por caminho.
#[derive(Debug)]
pub struct BufferCache {
    taxa_saida: u32,
    mapa: BTreeMap<(PathBuf, bool), Arc<SampleBuffer>>,
}

impl BufferCache {
    /// Cache para a taxa de saída `taxa_saida` (Hz).
    pub fn new(taxa_saida: u32) -> Self {
        Self {
            taxa_saida,
            mapa: BTreeMap::new(),
        }
    }

    /// Taxa de saída.
    pub fn taxa_saida(&self) -> u32 {
        self.taxa_saida
    }

    fn chave(caminho: &Path) -> PathBuf {
        std::fs::canonicalize(caminho).unwrap_or_else(|_| caminho.to_path_buf())
    }

    /// Carrega (ou devolve do cache) um WAV ou OGG Vorbis já na taxa de saída.
    pub fn carregar(&mut self, caminho: impl AsRef<Path>) -> Result<Arc<SampleBuffer>, AudioError> {
        self.carregar_com(caminho.as_ref(), false)
    }

    /// Como [`BufferCache::carregar`], mas tratando o áudio como laço ao reamostrar (músicas).
    pub fn carregar_ciclico(
        &mut self,
        caminho: impl AsRef<Path>,
    ) -> Result<Arc<SampleBuffer>, AudioError> {
        self.carregar_com(caminho.as_ref(), true)
    }

    fn carregar_com(
        &mut self,
        caminho: &Path,
        ciclico: bool,
    ) -> Result<Arc<SampleBuffer>, AudioError> {
        let chave = (Self::chave(caminho), ciclico);
        if let Some(b) = self.mapa.get(&chave) {
            return Ok(b.clone());
        }
        let bruto = SampleBuffer::carregar(caminho)?;
        let previsto = bruto.bytes() as u64 * self.taxa_saida as u64 / bruto.taxa() as u64;
        if previsto > LIMITE_DECODIFICADO as u64 {
            return Err(decodificar::grande_demais(caminho));
        }
        let pronto = Arc::new(bruto.reamostrar(self.taxa_saida, ciclico));
        self.mapa.insert(chave, pronto.clone());
        Ok(pronto)
    }

    /// Adapta um buffer qualquer à taxa de saída (sem guardar no cache).
    pub fn adaptar(&self, buffer: Arc<SampleBuffer>) -> Arc<SampleBuffer> {
        if buffer.taxa() == self.taxa_saida {
            buffer
        } else {
            Arc::new(buffer.reamostrar(self.taxa_saida, false))
        }
    }

    /// Remove um arquivo do cache (próxima carga relê do disco).
    pub fn remover(&mut self, caminho: impl AsRef<Path>) {
        let c = Self::chave(caminho.as_ref());
        self.mapa.remove(&(c.clone(), false));
        self.mapa.remove(&(c, true));
    }

    /// Esvazia o cache.
    pub fn limpar(&mut self) {
        self.mapa.clear();
    }

    /// Quantos buffers estão no cache.
    pub fn len(&self) -> usize {
        self.mapa.len()
    }

    /// Cache vazio.
    pub fn is_empty(&self) -> bool {
        self.mapa.is_empty()
    }

    /// Memória ocupada pelas amostras, em bytes.
    pub fn bytes(&self) -> usize {
        self.mapa.values().map(|b| b.bytes()).sum()
    }
}

/// Cache compartilhado entre o motor, o diretor de música e o tocador de falas (só a thread
/// principal usa; o mutex nunca é disputado pela thread de áudio).
pub(crate) type CacheCompartilhado = Arc<Mutex<BufferCache>>;

/// Trava o cache, recuperando-o mesmo se outra thread entrou em pânico com ele travado.
pub(crate) fn travar(cache: &CacheCompartilhado) -> MutexGuard<'_, BufferCache> {
    cache.lock().unwrap_or_else(|e| e.into_inner())
}
