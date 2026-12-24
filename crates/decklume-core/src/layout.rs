//! Configuração de grade, páginas e botões do painel em `config.json`.

use std::collections::HashSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::watch;

use crate::aparelhos::ErroArmazenamento;
use crate::persistencia::{caminho_em_config_dir, gravar_atomico, preservar_arquivo_invalido};
use crate::protocolo::botao_id_valido;

/// Versão atual do formato de `config.json`.
pub const VERSAO_ARQUIVO_CONFIG: u32 = 1;

pub const MIN_LINHAS_GRADE: u8 = 1;
pub const MAX_LINHAS_GRADE: u8 = 6;
pub const LINHAS_GRADE_PADRAO: u8 = 3;

pub const MIN_COLUNAS_GRADE: u8 = 1;
pub const MAX_COLUNAS_GRADE: u8 = 8;
pub const COLUNAS_GRADE_PADRAO: u8 = 5;

pub const MIN_PAGINAS: usize = 1;
pub const MAX_PAGINAS: usize = 20;

pub const MAX_CARACTERES_ROTULO: usize = 24;
pub const MAX_ARGUMENTOS_PROGRAMA: usize = 32;
pub const MAX_CARACTERES_ARGUMENTO: usize = 1024;
pub const MAX_CARACTERES_URL: usize = 2048;
pub const MAX_CARACTERES_CAMINHO: usize = 4096;

/// Quantidade de bytes aleatórios usados ao gerar IDs no PC (12 caracteres em base64url).
pub const TAMANHO_ID_ALEATORIO_BYTES: usize = 9;

const NOME_ARQUIVO_CONFIG: &str = "config.json";

/// Dimensões da grade exibida no painel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Grade {
    pub linhas: u8,
    pub colunas: u8,
}

impl Default for Grade {
    fn default() -> Self {
        Self {
            linhas: LINHAS_GRADE_PADRAO,
            colunas: COLUNAS_GRADE_PADRAO,
        }
    }
}

/// Modificador de tecla em ordem canônica (`ctrl`, `alt`, `shift`, `super`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModificadorTecla {
    Ctrl,
    Alt,
    Shift,
    Super,
}

/// Lista fechada de teclas permitidas em atalhos de teclado (nunca texto livre).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TeclaAtalho {
    A,
    B,
    C,
    D,
    E,
    F,
    G,
    H,
    I,
    J,
    K,
    L,
    M,
    N,
    O,
    P,
    Q,
    R,
    S,
    T,
    U,
    V,
    W,
    X,
    Y,
    Z,
    #[serde(rename = "0")]
    D0,
    #[serde(rename = "1")]
    D1,
    #[serde(rename = "2")]
    D2,
    #[serde(rename = "3")]
    D3,
    #[serde(rename = "4")]
    D4,
    #[serde(rename = "5")]
    D5,
    #[serde(rename = "6")]
    D6,
    #[serde(rename = "7")]
    D7,
    #[serde(rename = "8")]
    D8,
    #[serde(rename = "9")]
    D9,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
    F13,
    F14,
    F15,
    F16,
    F17,
    F18,
    F19,
    F20,
    F21,
    F22,
    F23,
    F24,
    Enter,
    Esc,
    Tab,
    Espaco,
    Backspace,
    Delete,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    Cima,
    Baixo,
    Esquerda,
    Direita,
    PrintScreen,
}

/// Combinação de teclas com modificadores em ordem canônica e tecla obrigatória.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Atalho {
    #[serde(default)]
    pub modificadores: Vec<ModificadorTecla>,
    pub tecla: TeclaAtalho,
}

impl Atalho {
    /// Constrói um `Atalho` com os modificadores já ordenados na ordem canônica.
    pub fn de_partes(modificadores: &[ModificadorTecla], tecla: TeclaAtalho) -> Self {
        let mut ordenados = modificadores.to_vec();
        ordenados.sort_unstable();
        Self {
            modificadores: ordenados,
            tecla,
        }
    }

    /// Retorna os modificadores ordenados na ordem canônica (`ctrl`, `alt`, `shift`, `super`).
    pub fn modificadores_canonicos(&self) -> Vec<ModificadorTecla> {
        let mut ordenados = self.modificadores.clone();
        ordenados.sort_unstable();
        ordenados
    }
}

/// Ação executada no PC quando o botão correspondente é acionado.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "tipo", rename_all = "snake_case", deny_unknown_fields)]
pub enum AcaoBotao {
    Programa {
        caminho: String,
        #[serde(default)]
        argumentos: Vec<String>,
    },
    Site {
        url: String,
    },
    Pasta {
        caminho: String,
    },
    Atalho {
        #[serde(default)]
        modificadores: Vec<ModificadorTecla>,
        tecla: TeclaAtalho,
    },
}

impl AcaoBotao {
    /// Nome curto do tipo da ação para registro em log no PC (sem dados sensíveis).
    pub fn tipo_str(&self) -> &'static str {
        match self {
            Self::Programa { .. } => "programa",
            Self::Site { .. } => "site",
            Self::Pasta { .. } => "pasta",
            Self::Atalho { .. } => "atalho",
        }
    }
}

/// Configuração completa de um botão armazenada em `config.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BotaoConfig {
    #[serde(default)]
    pub id: String,
    pub linha: u8,
    pub coluna: u8,
    pub rotulo: String,
    pub cor: String,
    pub acao: AcaoBotao,
}

/// Página de botões armazenada em `config.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PaginaConfig {
    #[serde(default)]
    pub id: String,
    pub nome: String,
    #[serde(default)]
    pub botoes: Vec<BotaoConfig>,
}

/// Configuração completa de layout e ações do usuário no PC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConfigLayout {
    pub grade: Grade,
    pub paginas: Vec<PaginaConfig>,
}

impl ConfigLayout {
    /// Layout inicial padrão: grade 3×5 com uma página "Principal" vazia.
    pub fn padrao() -> Self {
        Self {
            grade: Grade::default(),
            paginas: vec![PaginaConfig {
                id: "principal".to_owned(),
                nome: "Principal".to_owned(),
                botoes: Vec::new(),
            }],
        }
    }
}

impl Default for ConfigLayout {
    fn default() -> Self {
        Self::padrao()
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ArquivoConfigJson {
    versao: u32,
    grade: Grade,
    paginas: Vec<PaginaConfig>,
}

/// Projeção pública de um botão enviada ao celular (nunca inclui `acao`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BotaoPublico {
    pub id: String,
    pub linha: u8,
    pub coluna: u8,
    pub rotulo: String,
    pub cor: String,
}

/// Projeção pública de uma página enviada ao celular.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PaginaPublica {
    pub id: String,
    pub nome: String,
    pub botoes: Vec<BotaoPublico>,
}

/// Visão do layout enviada ao celular (sem ações, caminhos, URLs ou argumentos).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LayoutPublico {
    pub revisao: u64,
    pub grade: Grade,
    pub paginas: Vec<PaginaPublica>,
}

impl LayoutPublico {
    /// Constrói a projeção pública a partir da configuração completa do PC.
    pub fn de_config(config: &ConfigLayout, revisao: u64) -> Self {
        Self {
            revisao,
            grade: config.grade,
            paginas: config
                .paginas
                .iter()
                .map(|pagina| PaginaPublica {
                    id: pagina.id.clone(),
                    nome: pagina.nome.clone(),
                    botoes: pagina
                        .botoes
                        .iter()
                        .map(|botao| BotaoPublico {
                            id: botao.id.clone(),
                            linha: botao.linha,
                            coluna: botao.coluna,
                            rotulo: botao.rotulo.clone(),
                            cor: botao.cor.clone(),
                        })
                        .collect(),
                })
                .collect(),
        }
    }
}

/// Erro de validação estruturado indicando o campo exato que falhou.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Error)]
#[serde(rename_all = "camelCase")]
#[error("{mensagem}")]
pub struct ErroValidacaoLayout {
    pub campo: String,
    pub mensagem: String,
}

impl ErroValidacaoLayout {
    fn novo(campo: impl Into<String>, mensagem: impl Into<String>) -> Self {
        Self {
            campo: campo.into(),
            mensagem: mensagem.into(),
        }
    }
}

/// Erros possíveis ao validar ou persistir o layout.
#[derive(Debug, Error)]
pub enum ErroLayout {
    #[error(transparent)]
    Validacao(#[from] ErroValidacaoLayout),
    #[error(transparent)]
    Armazenamento(#[from] ErroArmazenamento),
}

/// Retorna o caminho padrão `<config_dir>/decklume/config.json`.
pub fn caminho_config_padrao() -> Result<PathBuf, ErroArmazenamento> {
    caminho_em_config_dir(NOME_ARQUIVO_CONFIG)
}

/// Gera um identificador aleatório curto em base64url (9 bytes do CSPRNG -> 12 caracteres).
pub fn gerar_id_curto() -> Result<String, ErroArmazenamento> {
    let mut bytes = [0_u8; TAMANHO_ID_ALEATORIO_BYTES];
    getrandom::fill(&mut bytes).map_err(|_| ErroArmazenamento::FalhaAleatoriedade)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

/// Verifica se `texto` possui entre 1 e `max_chars` caracteres imprimíveis e não é só espaços.
pub fn validar_texto_imprimivel(texto: &str, max_chars: usize) -> bool {
    !texto.trim().is_empty()
        && (1..=max_chars).contains(&texto.chars().count())
        && !texto.chars().any(char::is_control)
}

/// Verifica se `cor` segue exatamente o formato `#rrggbb` (hexadecimal).
pub fn validar_cor_hex(cor: &str) -> bool {
    let bytes = cor.as_bytes();
    bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(u8::is_ascii_hexdigit)
}

/// Valida que uma URL é `http` ou `https`, possui host, tem até 2048 caracteres e não tem controles.
pub fn validar_url_site(url: &str) -> Result<url::Url, ErroValidacaoLayout> {
    if url.trim().is_empty() {
        return Err(ErroValidacaoLayout::novo(
            "url",
            "Informe o endereço do site.",
        ));
    }
    if url.chars().count() > MAX_CARACTERES_URL {
        return Err(ErroValidacaoLayout::novo(
            "url",
            format!("O endereço deve ter no máximo {MAX_CARACTERES_URL} caracteres."),
        ));
    }
    if url.chars().any(char::is_control) {
        return Err(ErroValidacaoLayout::novo(
            "url",
            "O endereço contém caracteres inválidos.",
        ));
    }
    let interpretada = url::Url::parse(url).map_err(|_| {
        ErroValidacaoLayout::novo(
            "url",
            "Informe uma URL válida iniciada por http:// ou https://.",
        )
    })?;
    if !matches!(interpretada.scheme(), "http" | "https") {
        return Err(ErroValidacaoLayout::novo(
            "url",
            "Apenas endereços http:// ou https:// são permitidos.",
        ));
    }
    if !interpretada.has_host() {
        return Err(ErroValidacaoLayout::novo(
            "url",
            "O endereço do site precisa ter um domínio ou IP válido.",
        ));
    }
    Ok(interpretada)
}

/// Valida que um caminho é absoluto, sem NUL ou controles, e dentro do limite de tamanho.
pub fn validar_caminho_absoluto(caminho: &str) -> Result<(), ErroValidacaoLayout> {
    if caminho.trim().is_empty() {
        return Err(ErroValidacaoLayout::novo(
            "caminho",
            "Informe um caminho absoluto.",
        ));
    }
    if caminho.contains('\0') || caminho.chars().any(char::is_control) {
        return Err(ErroValidacaoLayout::novo(
            "caminho",
            "O caminho contém caracteres inválidos.",
        ));
    }
    if caminho.chars().count() > MAX_CARACTERES_CAMINHO {
        return Err(ErroValidacaoLayout::novo(
            "caminho",
            format!("O caminho deve ter no máximo {MAX_CARACTERES_CAMINHO} caracteres."),
        ));
    }
    if !Path::new(caminho).is_absolute() {
        return Err(ErroValidacaoLayout::novo(
            "caminho",
            "Informe um caminho absoluto completo.",
        ));
    }
    Ok(())
}

/// Valida a lista de argumentos de programa (até 32 itens de até 1024 caracteres, sem NUL).
pub fn validar_argumentos_programa(argumentos: &[String]) -> Result<(), ErroValidacaoLayout> {
    if argumentos.len() > MAX_ARGUMENTOS_PROGRAMA {
        return Err(ErroValidacaoLayout::novo(
            "argumentos",
            format!("Informe no máximo {MAX_ARGUMENTOS_PROGRAMA} argumentos."),
        ));
    }
    for arg in argumentos {
        if arg.contains('\0') {
            return Err(ErroValidacaoLayout::novo(
                "argumentos",
                "Argumentos não podem conter caractere NUL.",
            ));
        }
        if arg.chars().count() > MAX_CARACTERES_ARGUMENTO {
            return Err(ErroValidacaoLayout::novo(
                "argumentos",
                format!("Cada argumento deve ter no máximo {MAX_CARACTERES_ARGUMENTO} caracteres."),
            ));
        }
    }
    Ok(())
}

/// Valida que os modificadores do atalho não contêm repetições.
pub fn validar_atalho(
    modificadores: &[ModificadorTecla],
    _tecla: TeclaAtalho,
) -> Result<(), ErroValidacaoLayout> {
    let mut vistos = HashSet::with_capacity(modificadores.len());
    for modificador in modificadores {
        if !vistos.insert(*modificador) {
            return Err(ErroValidacaoLayout::novo(
                "atalho",
                "O atalho não pode repetir modificadores.",
            ));
        }
    }
    Ok(())
}

/// Função pura que valida toda a estrutura do `ConfigLayout`.
pub fn validar_config(config: &ConfigLayout) -> Result<(), ErroValidacaoLayout> {
    if !(MIN_LINHAS_GRADE..=MAX_LINHAS_GRADE).contains(&config.grade.linhas) {
        return Err(ErroValidacaoLayout::novo(
            "grade.linhas",
            format!("A grade deve ter entre {MIN_LINHAS_GRADE} e {MAX_LINHAS_GRADE} linhas."),
        ));
    }
    if !(MIN_COLUNAS_GRADE..=MAX_COLUNAS_GRADE).contains(&config.grade.colunas) {
        return Err(ErroValidacaoLayout::novo(
            "grade.colunas",
            format!("A grade deve ter entre {MIN_COLUNAS_GRADE} e {MAX_COLUNAS_GRADE} colunas."),
        ));
    }
    if !(MIN_PAGINAS..=MAX_PAGINAS).contains(&config.paginas.len()) {
        return Err(ErroValidacaoLayout::novo(
            "paginas",
            format!("O painel deve ter entre {MIN_PAGINAS} e {MAX_PAGINAS} páginas."),
        ));
    }

    let mut ids_paginas = HashSet::with_capacity(config.paginas.len());
    let mut ids_botoes = HashSet::new();

    for pagina in &config.paginas {
        if !botao_id_valido(&pagina.id) || !ids_paginas.insert(pagina.id.as_str()) {
            return Err(ErroValidacaoLayout::novo(
                "pagina.id",
                "Identificador de página inválido ou repetido.",
            ));
        }
        if !validar_texto_imprimivel(&pagina.nome, MAX_CARACTERES_ROTULO) {
            return Err(ErroValidacaoLayout::novo(
                "pagina.nome",
                format!(
                    "O nome da página deve ter de 1 a {MAX_CARACTERES_ROTULO} caracteres imprimíveis."
                ),
            ));
        }

        let mut celulas_ocupadas = HashSet::with_capacity(pagina.botoes.len());
        for botao in &pagina.botoes {
            if !botao_id_valido(&botao.id) || !ids_botoes.insert(botao.id.as_str()) {
                return Err(ErroValidacaoLayout::novo(
                    "botao.id",
                    "Identificador de botão inválido ou repetido.",
                ));
            }
            if botao.linha >= config.grade.linhas || botao.coluna >= config.grade.colunas {
                return Err(ErroValidacaoLayout::novo(
                    "posicao",
                    "A posição do botão está fora dos limites da grade.",
                ));
            }
            if !celulas_ocupadas.insert((botao.linha, botao.coluna)) {
                return Err(ErroValidacaoLayout::novo(
                    "posicao",
                    "Já existe um botão nessa célula da página.",
                ));
            }
            if !validar_texto_imprimivel(&botao.rotulo, MAX_CARACTERES_ROTULO) {
                return Err(ErroValidacaoLayout::novo(
                    "rotulo",
                    format!(
                        "O rótulo deve ter de 1 a {MAX_CARACTERES_ROTULO} caracteres imprimíveis."
                    ),
                ));
            }
            if !validar_cor_hex(&botao.cor) {
                return Err(ErroValidacaoLayout::novo(
                    "cor",
                    "Escolha uma cor válida no formato #rrggbb.",
                ));
            }
            validar_acao(&botao.acao)?;
        }
    }

    Ok(())
}

fn validar_acao(acao: &AcaoBotao) -> Result<(), ErroValidacaoLayout> {
    match acao {
        AcaoBotao::Programa {
            caminho,
            argumentos,
        } => {
            validar_caminho_absoluto(caminho)?;
            validar_argumentos_programa(argumentos)?;
        }
        AcaoBotao::Site { url } => {
            validar_url_site(url)?;
        }
        AcaoBotao::Pasta { caminho } => {
            validar_caminho_absoluto(caminho)?;
        }
        AcaoBotao::Atalho {
            modificadores,
            tecla,
        } => {
            validar_atalho(modificadores, *tecla)?;
        }
    }
    Ok(())
}

fn ordenar_modificadores_canonicos(config: &mut ConfigLayout) {
    for pagina in &mut config.paginas {
        for botao in &mut pagina.botoes {
            if let AcaoBotao::Atalho { modificadores, .. } = &mut botao.acao {
                modificadores.sort_unstable();
            }
        }
    }
}

struct EstadoLayout {
    caminho: PathBuf,
    config: ConfigLayout,
    revisao: u64,
}

/// Gerencia a leitura, validação, gravação atômica e difusão em tempo real do layout.
pub struct GerenciadorLayout {
    estado: Mutex<EstadoLayout>,
    tx_publico: watch::Sender<LayoutPublico>,
}

impl GerenciadorLayout {
    /// Carrega `config.json`. Se ausente, inicia com o padrão; se corrompido ou incompatível,
    /// preserva em `config.json.invalido-<timestamp>` e inicia com o padrão.
    pub fn carregar(caminho: PathBuf) -> Result<Self, ErroArmazenamento> {
        let config = match std::fs::read_to_string(&caminho) {
            Ok(conteudo) => match interpretar_arquivo_config(&conteudo) {
                Some(valida) => valida,
                None => {
                    preservar_arquivo_invalido(&caminho, "arquivo de configuração")?;
                    ConfigLayout::padrao()
                }
            },
            Err(erro) if erro.kind() == ErrorKind::NotFound => ConfigLayout::padrao(),
            Err(_) => {
                preservar_arquivo_invalido(&caminho, "arquivo de configuração")?;
                ConfigLayout::padrao()
            }
        };

        let revisao = 1_u64;
        let publico = LayoutPublico::de_config(&config, revisao);
        let (tx_publico, _) = watch::channel(publico);

        Ok(Self {
            estado: Mutex::new(EstadoLayout {
                caminho,
                config,
                revisao,
            }),
            tx_publico,
        })
    }

    /// Retorna uma cópia da configuração completa atual (com ações) para a janela do PC.
    pub fn obter(&self) -> ConfigLayout {
        self.estado
            .lock()
            .expect("mutex de layout não envenenado")
            .config
            .clone()
    }

    /// Retorna o snapshot público atual (sem ações) para o celular.
    pub fn layout_publico(&self) -> LayoutPublico {
        self.tx_publico.borrow().clone()
    }

    /// Assina atualizações futuras do layout público.
    pub fn assinar(&self) -> watch::Receiver<LayoutPublico> {
        self.tx_publico.subscribe()
    }

    /// Procura um botão pelo ID em qualquer página da configuração atual.
    pub fn buscar_botao(&self, botao_id: &str) -> Option<BotaoConfig> {
        let estado = self.estado.lock().expect("mutex de layout não envenenado");
        estado
            .config
            .paginas
            .iter()
            .flat_map(|p| p.botoes.iter())
            .find(|b| b.id == botao_id)
            .cloned()
    }

    /// Preenche IDs ausentes no PC, valida, grava atomicamente e notifica celulares conectados.
    pub fn salvar(&self, mut nova: ConfigLayout) -> Result<ConfigLayout, ErroLayout> {
        let mut estado = self.estado.lock().expect("mutex de layout não envenenado");

        preencher_ids_ausentes(&mut nova)?;
        validar_config(&nova)?;
        ordenar_modificadores_canonicos(&mut nova);

        let arquivo = ArquivoConfigJson {
            versao: VERSAO_ARQUIVO_CONFIG,
            grade: nova.grade,
            paginas: nova.paginas.clone(),
        };
        let conteudo = serde_json::to_string_pretty(&arquivo).map_err(ErroArmazenamento::from)?;
        gravar_atomico(&estado.caminho, &conteudo)?;

        estado.config = nova.clone();
        estado.revisao = estado.revisao.saturating_add(1);
        let publico = LayoutPublico::de_config(&estado.config, estado.revisao);
        self.tx_publico.send_replace(publico);

        Ok(nova)
    }
}

fn interpretar_arquivo_config(conteudo: &str) -> Option<ConfigLayout> {
    let arquivo: ArquivoConfigJson = serde_json::from_str(conteudo).ok()?;
    if arquivo.versao != VERSAO_ARQUIVO_CONFIG {
        return None;
    }
    let mut config = ConfigLayout {
        grade: arquivo.grade,
        paginas: arquivo.paginas,
    };
    validar_config(&config).ok()?;
    ordenar_modificadores_canonicos(&mut config);
    Some(config)
}

fn preencher_ids_ausentes(config: &mut ConfigLayout) -> Result<(), ErroArmazenamento> {
    let mut ids_paginas: HashSet<String> = config
        .paginas
        .iter()
        .filter(|p| !p.id.is_empty())
        .map(|p| p.id.clone())
        .collect();
    for pagina in &mut config.paginas {
        if pagina.id.is_empty() {
            pagina.id = gerar_id_unico(&mut ids_paginas)?;
        }
    }

    let mut ids_botoes: HashSet<String> = config
        .paginas
        .iter()
        .flat_map(|p| p.botoes.iter())
        .filter(|b| !b.id.is_empty())
        .map(|b| b.id.clone())
        .collect();
    for pagina in &mut config.paginas {
        for botao in &mut pagina.botoes {
            if botao.id.is_empty() {
                botao.id = gerar_id_unico(&mut ids_botoes)?;
            }
        }
    }
    Ok(())
}

fn gerar_id_unico(existentes: &mut HashSet<String>) -> Result<String, ErroArmazenamento> {
    loop {
        let candidato = gerar_id_curto()?;
        if existentes.insert(candidato.clone()) {
            return Ok(candidato);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn caminho_abs_teste() -> String {
        if cfg!(windows) {
            r"C:\Windows\System32\notepad.exe".to_owned()
        } else {
            "/usr/bin/env".to_owned()
        }
    }

    fn pasta_abs_teste() -> String {
        if cfg!(windows) {
            r"C:\Windows".to_owned()
        } else {
            "/tmp".to_owned()
        }
    }

    fn botao_valido(id: &str, linha: u8, coluna: u8) -> BotaoConfig {
        BotaoConfig {
            id: id.to_owned(),
            linha,
            coluna,
            rotulo: "Abrir".to_owned(),
            cor: "#0ea5e9".to_owned(),
            acao: AcaoBotao::Site {
                url: "https://example.com".to_owned(),
            },
        }
    }

    fn config_com_um_botao(botao: BotaoConfig) -> ConfigLayout {
        ConfigLayout {
            grade: Grade {
                linhas: 3,
                colunas: 5,
            },
            paginas: vec![PaginaConfig {
                id: "principal".to_owned(),
                nome: "Principal".to_owned(),
                botoes: vec![botao],
            }],
        }
    }

    #[test]
    fn padrao_tem_grade_3x5_e_pagina_principal_vazia() {
        let padrao = ConfigLayout::padrao();
        assert_eq!(
            padrao.grade,
            Grade {
                linhas: 3,
                colunas: 5
            }
        );
        assert_eq!(padrao.paginas.len(), 1);
        assert_eq!(padrao.paginas[0].nome, "Principal");
        assert!(padrao.paginas[0].botoes.is_empty());
        assert_eq!(validar_config(&padrao), Ok(()));
    }

    #[test]
    fn validacao_recusa_grade_paginas_celulas_rotulo_cor_e_acoes_invalidas() {
        // Grade fora de 1..=6 e 1..=8
        for (linhas, colunas, campo_esperado) in [
            (0, 5, "grade.linhas"),
            (7, 5, "grade.linhas"),
            (3, 0, "grade.colunas"),
            (3, 9, "grade.colunas"),
        ] {
            let mut cfg = ConfigLayout::padrao();
            cfg.grade = Grade { linhas, colunas };
            let err = validar_config(&cfg).unwrap_err();
            assert_eq!(err.campo, campo_esperado);
        }

        // Páginas 0 ou 21
        let sem_paginas = ConfigLayout {
            grade: Grade::default(),
            paginas: Vec::new(),
        };
        assert_eq!(validar_config(&sem_paginas).unwrap_err().campo, "paginas");

        let muitas_paginas = ConfigLayout {
            grade: Grade::default(),
            paginas: (0..=MAX_PAGINAS)
                .map(|i| PaginaConfig {
                    id: format!("p{i}"),
                    nome: format!("Pag {i}"),
                    botoes: Vec::new(),
                })
                .collect(),
        };
        assert_eq!(
            validar_config(&muitas_paginas).unwrap_err().campo,
            "paginas"
        );

        // Célula repetida na mesma página
        let mut cfg_dup = config_com_um_botao(botao_valido("b1", 1, 2));
        cfg_dup.paginas[0].botoes.push(botao_valido("b2", 1, 2));
        assert_eq!(validar_config(&cfg_dup).unwrap_err().campo, "posicao");

        // Botão fora da grade
        assert_eq!(
            validar_config(&config_com_um_botao(botao_valido("b1", 3, 0)))
                .unwrap_err()
                .campo,
            "posicao"
        );
        assert_eq!(
            validar_config(&config_com_um_botao(botao_valido("b1", 0, 5)))
                .unwrap_err()
                .campo,
            "posicao"
        );

        // ID de botão repetido entre páginas
        let cfg_id_dup = ConfigLayout {
            grade: Grade::default(),
            paginas: vec![
                PaginaConfig {
                    id: "p1".to_owned(),
                    nome: "Um".to_owned(),
                    botoes: vec![botao_valido("mesmo_id", 0, 0)],
                },
                PaginaConfig {
                    id: "p2".to_owned(),
                    nome: "Dois".to_owned(),
                    botoes: vec![botao_valido("mesmo_id", 0, 0)],
                },
            ],
        };
        assert_eq!(validar_config(&cfg_id_dup).unwrap_err().campo, "botao.id");

        // Rótulo vazio, só espaços, com controle e acima de 24 caracteres
        for rotulo in ["", "   ", "Oi\n", &"A".repeat(25)] {
            let mut b = botao_valido("b1", 0, 0);
            b.rotulo = rotulo.to_owned();
            assert_eq!(
                validar_config(&config_com_um_botao(b)).unwrap_err().campo,
                "rotulo"
            );
        }

        // Cor inválida
        for cor in ["red", "#fff", "#GGGGGG", "0ea5e9", "#1234567"] {
            let mut b = botao_valido("b1", 0, 0);
            b.cor = cor.to_owned();
            assert_eq!(
                validar_config(&config_com_um_botao(b)).unwrap_err().campo,
                "cor"
            );
        }

        // URL inválida (javascript:, file:, ftp:, sem host, >2048)
        let url_longa = format!("https://example.com/{}", "a".repeat(2040));
        for url in [
            "",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "ftp://example.com/a",
            "https://",
            "nao-eh-url",
            &url_longa,
        ] {
            let mut b = botao_valido("b1", 0, 0);
            b.acao = AcaoBotao::Site {
                url: url.to_owned(),
            };
            assert_eq!(
                validar_config(&config_com_um_botao(b)).unwrap_err().campo,
                "url",
                "URL deveria ser recusada: {url}"
            );
        }

        // URL http e https válidas
        for url in ["http://localhost:8080/painel", "https://example.com/a?x=1"] {
            let mut b = botao_valido("b1", 0, 0);
            b.acao = AcaoBotao::Site {
                url: url.to_owned(),
            };
            assert_eq!(validar_config(&config_com_um_botao(b)), Ok(()));
        }

        // Caminho relativo e com NUL recusados em Programa e Pasta
        for caminho in ["", "relativo/prog", "./script", "/tmp/com\0nul"] {
            let mut b_prog = botao_valido("b1", 0, 0);
            b_prog.acao = AcaoBotao::Programa {
                caminho: caminho.to_owned(),
                argumentos: Vec::new(),
            };
            assert_eq!(
                validar_config(&config_com_um_botao(b_prog))
                    .unwrap_err()
                    .campo,
                "caminho"
            );

            let mut b_pasta = botao_valido("b1", 0, 0);
            b_pasta.acao = AcaoBotao::Pasta {
                caminho: caminho.to_owned(),
            };
            assert_eq!(
                validar_config(&config_com_um_botao(b_pasta))
                    .unwrap_err()
                    .campo,
                "caminho"
            );
        }

        // Argumentos demais (>32), argumento >1024 ou com NUL
        let mut b_muitos = botao_valido("b1", 0, 0);
        b_muitos.acao = AcaoBotao::Programa {
            caminho: caminho_abs_teste(),
            argumentos: vec!["--flag".to_owned(); MAX_ARGUMENTOS_PROGRAMA + 1],
        };
        assert_eq!(
            validar_config(&config_com_um_botao(b_muitos))
                .unwrap_err()
                .campo,
            "argumentos"
        );

        let mut b_arg_longo = botao_valido("b1", 0, 0);
        b_arg_longo.acao = AcaoBotao::Programa {
            caminho: caminho_abs_teste(),
            argumentos: vec!["x".repeat(MAX_CARACTERES_ARGUMENTO + 1)],
        };
        assert_eq!(
            validar_config(&config_com_um_botao(b_arg_longo))
                .unwrap_err()
                .campo,
            "argumentos"
        );

        let mut b_arg_nul = botao_valido("b1", 0, 0);
        b_arg_nul.acao = AcaoBotao::Programa {
            caminho: caminho_abs_teste(),
            argumentos: vec!["a\0b".to_owned()],
        };
        assert_eq!(
            validar_config(&config_com_um_botao(b_arg_nul))
                .unwrap_err()
                .campo,
            "argumentos"
        );
    }

    #[test]
    fn salvar_gera_ids_9_bytes_base64url_e_layout_publico_omite_acao() {
        let dir = TempDir::new().unwrap();
        let caminho = dir.path().join("decklume").join("config.json");
        let gerenciador = GerenciadorLayout::carregar(caminho.clone()).unwrap();

        let nova = ConfigLayout {
            grade: Grade {
                linhas: 2,
                colunas: 4,
            },
            paginas: vec![PaginaConfig {
                id: String::new(),
                nome: "Trabalho".to_owned(),
                botoes: vec![
                    BotaoConfig {
                        id: String::new(),
                        linha: 0,
                        coluna: 1,
                        rotulo: "Docs".to_owned(),
                        cor: "#22c55e".to_owned(),
                        acao: AcaoBotao::Pasta {
                            caminho: pasta_abs_teste(),
                        },
                    },
                    BotaoConfig {
                        id: String::new(),
                        linha: 1,
                        coluna: 3,
                        rotulo: "Site".to_owned(),
                        cor: "#f59e0b".to_owned(),
                        acao: AcaoBotao::Site {
                            url: "https://example.com/segredo-url".to_owned(),
                        },
                    },
                ],
            }],
        };

        let salva = gerenciador.salvar(nova).unwrap();
        assert_eq!(salva.paginas[0].id.len(), 12);
        assert_eq!(salva.paginas[0].botoes[0].id.len(), 12);
        assert_eq!(salva.paginas[0].botoes[1].id.len(), 12);
        assert_ne!(salva.paginas[0].botoes[0].id, salva.paginas[0].botoes[1].id);

        let publico = gerenciador.layout_publico();
        assert_eq!(publico.revisao, 2);
        let json_publico = serde_json::to_string(&publico).unwrap();
        assert!(!json_publico.contains("acao"));
        assert!(!json_publico.contains("example.com"));
        assert!(!json_publico.contains(&pasta_abs_teste()));

        let recarregado = GerenciadorLayout::carregar(caminho).unwrap();
        assert_eq!(recarregado.obter(), salva);
    }

    #[cfg(unix)]
    #[test]
    fn grava_atomicamente_com_permissoes_0700_0600_e_sem_temporarios() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TempDir::new().unwrap();
        let pasta = dir.path().join("cfg");
        let caminho = pasta.join("config.json");
        let gerenciador = GerenciadorLayout::carregar(caminho.clone()).unwrap();

        gerenciador.salvar(ConfigLayout::padrao()).unwrap();

        let modo_pasta = std::fs::metadata(&pasta).unwrap().permissions().mode() & 0o777;
        assert_eq!(modo_pasta, 0o700);
        let modo_arquivo = std::fs::metadata(&caminho).unwrap().permissions().mode() & 0o777;
        assert_eq!(modo_arquivo, 0o600);

        let arquivos: Vec<String> = std::fs::read_dir(&pasta)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(arquivos, vec!["config.json".to_owned()]);
    }

    #[test]
    fn preserva_config_corrompido_e_versao_desconhecida_e_nao_grava_invalido() {
        let dir = TempDir::new().unwrap();
        let caminho = dir.path().join("config.json");

        std::fs::write(&caminho, "{quebrado").unwrap();
        let g1 = GerenciadorLayout::carregar(caminho.clone()).unwrap();
        assert_eq!(g1.obter(), ConfigLayout::padrao());
        assert!(!caminho.exists());

        let versao_99 = r#"{"versao":99,"grade":{"linhas":3,"colunas":5},"paginas":[]}"#;
        std::fs::write(&caminho, versao_99).unwrap();
        let g2 = GerenciadorLayout::carregar(caminho.clone()).unwrap();
        assert_eq!(g2.obter(), ConfigLayout::padrao());
        assert!(!caminho.exists());

        let backups: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("config.json.invalido-")
            })
            .collect();
        assert_eq!(backups.len(), 2);

        // Salvar inválido nunca grava no disco nem atualiza revisão.
        let mut invalido = ConfigLayout::padrao();
        invalido.grade.linhas = 0;
        assert!(g2.salvar(invalido).is_err());
        assert!(!caminho.exists());
        assert_eq!(g2.layout_publico().revisao, 1);
    }

    #[test]
    fn buscar_botao_acha_em_qualquer_pagina_e_devolve_none_para_id_desconhecido() {
        let dir = TempDir::new().unwrap();
        let caminho = dir.path().join("config.json");
        let gerenciador = GerenciadorLayout::carregar(caminho).unwrap();

        let caminho_privado = pasta_abs_teste();
        let config = ConfigLayout {
            grade: Grade {
                linhas: 2,
                colunas: 3,
            },
            paginas: vec![
                PaginaConfig {
                    id: "pag_a".to_owned(),
                    nome: "A".to_owned(),
                    botoes: vec![BotaoConfig {
                        id: "btn_a".to_owned(),
                        linha: 0,
                        coluna: 0,
                        rotulo: "Alfa".to_owned(),
                        cor: "#0ea5e9".to_owned(),
                        acao: AcaoBotao::Site {
                            url: "https://example.com".to_owned(),
                        },
                    }],
                },
                PaginaConfig {
                    id: "pag_b".to_owned(),
                    nome: "B".to_owned(),
                    botoes: vec![BotaoConfig {
                        id: "btn_b".to_owned(),
                        linha: 1,
                        coluna: 2,
                        rotulo: "Beta".to_owned(),
                        cor: "#22c55e".to_owned(),
                        acao: AcaoBotao::Pasta {
                            caminho: caminho_privado.clone(),
                        },
                    }],
                },
            ],
        };
        gerenciador.salvar(config).unwrap();

        let encontrado_a = gerenciador.buscar_botao("btn_a").expect("btn_a existe");
        assert_eq!(encontrado_a.rotulo, "Alfa");
        assert!(matches!(encontrado_a.acao, AcaoBotao::Site { .. }));

        let encontrado_b = gerenciador
            .buscar_botao("btn_b")
            .expect("btn_b existe na segunda página");
        assert!(
            matches!(encontrado_b.acao, AcaoBotao::Pasta { caminho } if caminho == caminho_privado)
        );

        assert!(gerenciador.buscar_botao("nao_existe").is_none());
        // ID vazio nunca pode encontrar nada (botões salvos sempre têm ID gerado).
        assert!(gerenciador.buscar_botao("").is_none());
    }

    #[test]
    fn layout_publico_nunca_contem_acao_caminho_url_ou_argumentos_na_serializacao() {
        let caminho_privado = pasta_abs_teste();
        let url_privada = "https://segredo.example.com/privado?token=abc123".to_owned();
        let argumento_privado = "--senha-interna=xyz".to_owned();
        let config = ConfigLayout {
            grade: Grade {
                linhas: 2,
                colunas: 2,
            },
            paginas: vec![PaginaConfig {
                id: "p1".to_owned(),
                nome: "Única".to_owned(),
                botoes: vec![
                    BotaoConfig {
                        id: "b_prog".to_owned(),
                        linha: 0,
                        coluna: 0,
                        rotulo: "Prog".to_owned(),
                        cor: "#0ea5e9".to_owned(),
                        acao: AcaoBotao::Programa {
                            caminho: caminho_abs_teste(),
                            argumentos: vec![argumento_privado.clone()],
                        },
                    },
                    BotaoConfig {
                        id: "b_site".to_owned(),
                        linha: 0,
                        coluna: 1,
                        rotulo: "Site".to_owned(),
                        cor: "#22c55e".to_owned(),
                        acao: AcaoBotao::Site {
                            url: url_privada.clone(),
                        },
                    },
                    BotaoConfig {
                        id: "b_pasta".to_owned(),
                        linha: 1,
                        coluna: 1,
                        rotulo: "Pasta".to_owned(),
                        cor: "#f59e0b".to_owned(),
                        acao: AcaoBotao::Pasta {
                            caminho: caminho_privado.clone(),
                        },
                    },
                ],
            }],
        };

        let publico = LayoutPublico::de_config(&config, 7);
        assert_eq!(publico.revisao, 7);
        assert_eq!(publico.paginas[0].botoes.len(), 3);

        let json = serde_json::to_string(&publico).unwrap();
        assert!(
            !json.contains("acao"),
            "layout público não deve conter acao"
        );
        assert!(!json.contains(&caminho_abs_teste()));
        assert!(!json.contains(&caminho_privado));
        assert!(!json.contains(&url_privada));
        assert!(!json.contains(&argumento_privado));
        // Mas deve conter os campos públicos do botão.
        assert!(json.contains("b_prog"));
        assert!(json.contains("b_site"));
        assert!(json.contains("Única"));
        assert!(json.contains("#0ea5e9"));
    }

    #[test]
    fn validacao_atalho_recusa_repetidos_desconhecidos_tecla_invalida_ausente_e_extra() {
        // Modificador repetido recusado na validação pura.
        let mut b_dup = botao_valido("b1", 0, 0);
        b_dup.acao = AcaoBotao::Atalho {
            modificadores: vec![ModificadorTecla::Ctrl, ModificadorTecla::Ctrl],
            tecla: TeclaAtalho::M,
        };
        assert_eq!(
            validar_config(&config_com_um_botao(b_dup))
                .unwrap_err()
                .campo,
            "atalho"
        );

        // JSONs inválidos recusados pelo serde (deny_unknown_fields + enum fechado).
        let invalidos = [
            r#"{"tipo":"atalho","modificadores":["ctrl"],"tecla":"invalida"}"#,
            r#"{"tipo":"atalho","modificadores":["ctrl"],"tecla":"ç"}"#,
            r#"{"tipo":"atalho","modificadores":["ctrl"]}"#,
            r#"{"tipo":"atalho","modificadores":["meta"],"tecla":"m"}"#,
            r#"{"tipo":"atalho","modificadores":["ctrl"],"tecla":"m","extra":true}"#,
            r#"{"tipo":"atalho","modificadores":["ctrl"],"tecla":"PageUp"}"#,
        ];
        for entrada in invalidos {
            assert!(
                serde_json::from_str::<AcaoBotao>(entrada).is_err(),
                "JSON de atalho deveria ser recusado: {entrada}"
            );
        }

        // Teclas especiais e dígitos serializam nos nomes exatos esperados.
        let casos = [
            (TeclaAtalho::D0, "0"),
            (TeclaAtalho::D9, "9"),
            (TeclaAtalho::F1, "f1"),
            (TeclaAtalho::F24, "f24"),
            (TeclaAtalho::Espaco, "espaco"),
            (TeclaAtalho::PageUp, "pageup"),
            (TeclaAtalho::PageDown, "pagedown"),
            (TeclaAtalho::PrintScreen, "printscreen"),
            (TeclaAtalho::Cima, "cima"),
            (TeclaAtalho::Direita, "direita"),
        ];
        for (tecla, esperado) in casos {
            let acao = AcaoBotao::Atalho {
                modificadores: Vec::new(),
                tecla,
            };
            let json = serde_json::to_string(&acao).unwrap();
            assert_eq!(
                json,
                format!(r#"{{"tipo":"atalho","modificadores":[],"tecla":"{esperado}"}}"#)
            );
        }
    }

    #[test]
    fn salvar_ordena_modificadores_canonicos_aceita_vazio_e_carrega_config_antiga() {
        let dir = TempDir::new().unwrap();
        let caminho = dir.path().join("config.json");
        let gerenciador = GerenciadorLayout::carregar(caminho.clone()).unwrap();

        let cfg = ConfigLayout {
            grade: Grade {
                linhas: 2,
                colunas: 2,
            },
            paginas: vec![PaginaConfig {
                id: "p1".to_owned(),
                nome: "Atalhos".to_owned(),
                botoes: vec![
                    BotaoConfig {
                        id: "b_todos".to_owned(),
                        linha: 0,
                        coluna: 0,
                        rotulo: "Todos".to_owned(),
                        cor: "#0ea5e9".to_owned(),
                        acao: AcaoBotao::Atalho {
                            modificadores: vec![
                                ModificadorTecla::Super,
                                ModificadorTecla::Shift,
                                ModificadorTecla::Alt,
                                ModificadorTecla::Ctrl,
                            ],
                            tecla: TeclaAtalho::M,
                        },
                    },
                    BotaoConfig {
                        id: "b_vazio".to_owned(),
                        linha: 0,
                        coluna: 1,
                        rotulo: "Esc".to_owned(),
                        cor: "#22c55e".to_owned(),
                        acao: AcaoBotao::Atalho {
                            modificadores: Vec::new(),
                            tecla: TeclaAtalho::Esc,
                        },
                    },
                ],
            }],
        };

        let salva = gerenciador.salvar(cfg).unwrap();
        assert_eq!(
            salva.paginas[0].botoes[0].acao,
            AcaoBotao::Atalho {
                modificadores: vec![
                    ModificadorTecla::Ctrl,
                    ModificadorTecla::Alt,
                    ModificadorTecla::Shift,
                    ModificadorTecla::Super,
                ],
                tecla: TeclaAtalho::M,
            }
        );

        let conteudo = std::fs::read_to_string(&caminho).unwrap();
        assert!(conteudo.contains(r#""ctrl""#));
        assert!(conteudo.contains(r#""super""#));
        let json_publico = serde_json::to_string(&gerenciador.layout_publico()).unwrap();
        assert!(!json_publico.contains("acao"));
        assert!(!json_publico.contains("atalho"));
        assert!(!json_publico.contains("modificadores"));
        assert!(!json_publico.contains("tecla"));

        // Config antiga (v1 sem nenhum atalho) continua carregando normalmente.
        let dir_antiga = TempDir::new().unwrap();
        let caminho_antigo = dir_antiga.path().join("config.json");
        let prog = serde_json::to_string(&caminho_abs_teste()).unwrap();
        let pasta = serde_json::to_string(&pasta_abs_teste()).unwrap();
        let json_antigo = format!(
            r##"{{
                "versao": 1,
                "grade": {{ "linhas": 2, "colunas": 3 }},
                "paginas": [
                    {{
                        "id": "principal",
                        "nome": "Principal",
                        "botoes": [
                            {{
                                "id": "b1",
                                "linha": 0,
                                "coluna": 0,
                                "rotulo": "Site",
                                "cor": "#0ea5e9",
                                "acao": {{ "tipo": "site", "url": "https://example.com" }}
                            }},
                            {{
                                "id": "b2",
                                "linha": 0,
                                "coluna": 1,
                                "rotulo": "Prog",
                                "cor": "#22c55e",
                                "acao": {{ "tipo": "programa", "caminho": {prog}, "argumentos": [] }}
                            }},
                            {{
                                "id": "b3",
                                "linha": 1,
                                "coluna": 0,
                                "rotulo": "Pasta",
                                "cor": "#f59e0b",
                                "acao": {{ "tipo": "pasta", "caminho": {pasta} }}
                            }}
                        ]
                    }}
                ]
            }}"##
        );
        std::fs::write(&caminho_antigo, json_antigo).unwrap();
        let recarregada = GerenciadorLayout::carregar(caminho_antigo).unwrap();
        assert_eq!(recarregada.obter().paginas[0].botoes.len(), 3);
    }
}
