//! Injeção segura de atalhos de teclado (Windows/Linux X11 via `enigo` e Linux Wayland via portal).

use std::fmt;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
#[cfg(target_os = "linux")]
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex, Once};
#[cfg(any(target_os = "linux", test))]
use std::time::Duration;

use thiserror::Error;
use tokio::sync::watch;

use crate::aparelhos::ErroArmazenamento;
use crate::layout::{Atalho, ModificadorTecla, TeclaAtalho};
use crate::persistencia::{caminho_em_config_dir, gravar_atomico};

/// Nome do arquivo que guarda o token de restauração do portal RemoteDesktop.
pub const NOME_ARQUIVO_TOKEN_PORTAL: &str = "portal-teclado.token";

/// Tamanho máximo aceito para o token de restauração lido do disco ou do portal.
const TAMANHO_MAXIMO_TOKEN_PORTAL: usize = 4096;

/// Prazo máximo para abertura da sessão do portal (tempo de o usuário aceitar o diálogo).
#[cfg(any(target_os = "linux", test))]
const PRAZO_ABERTURA_PORTAL: Duration = Duration::from_secs(60);

/// Prazo máximo para envio de uma combinação em sessão já aberta.
#[cfg(any(target_os = "linux", test))]
const PRAZO_ENVIO_PORTAL: Duration = Duration::from_secs(5);

/// Prazo curto para soltar teclas já pressionadas caso o envio estoure o tempo-limite.
#[cfg(any(target_os = "linux", test))]
const PRAZO_SOLTURA_PORTAL: Duration = Duration::from_secs(1);

/// Prazo curto para fechamento de sessão ao descartar ou encerrar.
#[cfg(any(target_os = "linux", test))]
const PRAZO_FECHAMENTO_PORTAL: Duration = Duration::from_secs(1);

/// Tamanho máximo do detalhe textual de erro registrado no log do PC.
const TAMANHO_MAXIMO_DETALHE_LOG: usize = 256;

/// Mensagem registrada no log quando o app é aberto sem nenhuma sessão gráfica.
#[cfg(any(target_os = "linux", test))]
const MSG_SEM_SESSAO_GRAFICA: &str = "app aberto fora da sessão gráfica (ex.: tmux/ssh/serviço); abra pelo terminal da área de trabalho";

/// Origem da detecção da sessão gráfica no processo atual.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrigemDeteccaoSessao {
    Env,
    SocketRuntimeDir,
    Nenhum,
}

impl OrigemDeteccaoSessao {
    /// Nome estável registrado no log de inicialização do backend de teclado.
    pub fn como_str(self) -> &'static str {
        match self {
            Self::Env => "env",
            Self::SocketRuntimeDir => "socket_runtime_dir",
            Self::Nenhum => "nenhum",
        }
    }
}

/// Tipo de sessão gráfica detectada.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessaoGrafica {
    Wayland,
    X11,
    Nenhuma,
}

/// Resultado da detecção de sessão gráfica com a origem usada.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeteccaoSessao {
    pub sessao: SessaoGrafica,
    pub origem: OrigemDeteccaoSessao,
}

/// Estado reativo da última falha do injetor de teclado (sem token nem combinação).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EstadoFalhaTeclado {
    pub sequencia: u64,
    pub motivo: Option<MotivoFalhaTeclado>,
}

fn publicar_falha(tx: &watch::Sender<EstadoFalhaTeclado>, motivo: Option<MotivoFalhaTeclado>) {
    match motivo {
        Some(novo) => {
            tx.send_modify(|estado| {
                estado.sequencia = estado.sequencia.wrapping_add(1);
                estado.motivo = Some(novo);
            });
        }
        None => {
            tx.send_if_modified(|estado| {
                if estado.motivo.is_some() {
                    estado.sequencia = estado.sequencia.wrapping_add(1);
                    estado.motivo = None;
                    true
                } else {
                    false
                }
            });
        }
    }
}

/// Motivo não sensível de falha no injetor de teclado (para log do PC).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotivoFalhaTeclado {
    SemSessaoGrafica,
    EnigoFalhou,
    PortalAusente,
    PortalNegado,
    PortalRespostaErro,
    ZbusErro,
    TempoEsgotado,
    CanalPortalEncerrado,
    ConfigIndisponivel,
}

impl MotivoFalhaTeclado {
    /// Nome estável e não sensível registrado no campo `motivo` do log.
    pub fn como_str(self) -> &'static str {
        match self {
            Self::SemSessaoGrafica => "sem_sessao_grafica",
            Self::EnigoFalhou => "enigo_falhou",
            Self::PortalAusente => "portal_ausente",
            Self::PortalNegado => "portal_negado",
            Self::PortalRespostaErro => "portal_resposta_erro",
            Self::ZbusErro => "zbus_erro",
            Self::TempoEsgotado => "tempo_esgotado",
            Self::CanalPortalEncerrado => "canal_portal_encerrado",
            Self::ConfigIndisponivel => "config_indisponivel",
        }
    }
}

/// Remove eventuais ocorrências do token e caracteres de controle antes de gravar no log.
fn sanitizar_detalhe_erro(detalhe: &str, token: Option<&str>) -> String {
    let mut texto = match token {
        Some(t) if !t.is_empty() => detalhe.replace(t, "[oculto]"),
        _ => detalhe.to_owned(),
    };
    if texto.chars().any(char::is_control) {
        texto = texto
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
    }
    texto
        .trim()
        .chars()
        .take(TAMANHO_MAXIMO_DETALHE_LOG)
        .collect()
}

/// Registra no log do PC o motivo não sensível da falha (nunca combinação nem token).
fn registrar_falha_injetor(motivo: MotivoFalhaTeclado, detalhe: Option<&str>, token: Option<&str>) {
    match detalhe.map(|d| sanitizar_detalhe_erro(d, token)) {
        Some(limpo) if !limpo.is_empty() => {
            tracing::warn!(
                motivo = motivo.como_str(),
                detalhe = %limpo,
                "falha no injetor de teclado"
            );
        }
        _ => {
            tracing::warn!(motivo = motivo.como_str(), "falha no injetor de teclado");
        }
    }
}

static BACKEND_LOGADO: Once = Once::new();

fn registrar_backend_escolhido_uma_vez() {
    BACKEND_LOGADO.call_once(|| {
        let deteccao = detectar_sessao_grafica();
        let wayland = deteccao.sessao == SessaoGrafica::Wayland;
        #[cfg(target_os = "linux")]
        let backend = match deteccao.sessao {
            SessaoGrafica::Wayland => "portal_wayland",
            SessaoGrafica::X11 => "enigo_x11",
            SessaoGrafica::Nenhuma => "indisponivel",
        };
        #[cfg(target_os = "windows")]
        let backend = "enigo_windows";
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        let backend = "indisponivel";
        tracing::info!(
            backend,
            wayland,
            deteccao = deteccao.origem.como_str(),
            "backend de teclado selecionado"
        );
    });
}

/// Erro genérico de injeção de teclado (nunca armazena token nem combinação de teclas).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ErroTeclado {
    #[error("Não foi possível enviar o atalho de teclado neste sistema.")]
    Indisponivel,
    #[error("Outro atalho já está em andamento.")]
    Ocupado,
    #[error("Falha ao enviar as teclas do atalho.")]
    FalhaEnvio,
}

/// Abstração para envio de atalhos de teclado (permite substituição em testes).
pub trait InjetorTeclas: Send + Sync {
    fn enviar(&self, atalho: &Atalho) -> Result<(), ErroTeclado>;
}

/// Representa uma tecla física enviada a um backend síncrono ou ao portal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TeclaFisica {
    Modificador(ModificadorTecla),
    Tecla(TeclaAtalho),
}

/// Dispositivo síncrono de baixo nível usado para enviar e soltar teclas com garantia `Drop`.
pub trait DispositivoTeclado {
    fn pressionar(&mut self, tecla: TeclaFisica) -> Result<(), ErroTeclado>;
    fn soltar(&mut self, tecla: TeclaFisica) -> Result<(), ErroTeclado>;
}

struct GuardaSoltar<'a, D: DispositivoTeclado + ?Sized> {
    dispositivo: &'a mut D,
    pressionadas: Vec<TeclaFisica>,
}

impl<'a, D: DispositivoTeclado + ?Sized> GuardaSoltar<'a, D> {
    fn novo(dispositivo: &'a mut D) -> Self {
        Self {
            dispositivo,
            pressionadas: Vec::new(),
        }
    }

    fn pressionar(&mut self, tecla: TeclaFisica) -> Result<(), ErroTeclado> {
        self.dispositivo.pressionar(tecla)?;
        self.pressionadas.push(tecla);
        Ok(())
    }

    fn soltar_uma(&mut self, tecla: TeclaFisica) -> Result<(), ErroTeclado> {
        let resultado = self.dispositivo.soltar(tecla);
        if let Some(pos) = self.pressionadas.iter().rposition(|t| *t == tecla) {
            self.pressionadas.remove(pos);
        }
        resultado
    }

    fn soltar_todas(&mut self) -> Result<(), ErroTeclado> {
        let mut primeiro_erro = None;
        while let Some(tecla) = self.pressionadas.pop() {
            if let Err(erro) = self.dispositivo.soltar(tecla)
                && primeiro_erro.is_none()
            {
                primeiro_erro = Some(erro);
            }
        }
        match primeiro_erro {
            Some(erro) => Err(erro),
            None => Ok(()),
        }
    }
}

impl<D: DispositivoTeclado + ?Sized> Drop for GuardaSoltar<'_, D> {
    fn drop(&mut self) {
        while let Some(tecla) = self.pressionadas.pop() {
            let _ = self.dispositivo.soltar(tecla);
        }
    }
}

/// Pressiona modificadores em ordem canônica, toca a tecla principal e solta tudo na ordem
/// inversa. Se qualquer etapa falhar no meio, o `Drop` solta todas as teclas já pressionadas.
pub fn executar_sequencia_sincrona<D: DispositivoTeclado + ?Sized>(
    dispositivo: &mut D,
    atalho: &Atalho,
) -> Result<(), ErroTeclado> {
    let mut guarda = GuardaSoltar::novo(dispositivo);
    for modificador in atalho.modificadores_canonicos() {
        guarda.pressionar(TeclaFisica::Modificador(modificador))?;
    }
    guarda.pressionar(TeclaFisica::Tecla(atalho.tecla))?;
    guarda.soltar_uma(TeclaFisica::Tecla(atalho.tecla))?;
    guarda.soltar_todas()
}

#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Clone, Copy, Default)]
struct AmbienteSessao<'a> {
    xdg_session_type: Option<&'a str>,
    wayland_display: Option<&'a str>,
    display: Option<&'a str>,
    _gdk_backend: Option<&'a str>,
}

#[cfg(any(target_os = "linux", test))]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TipoEntradaSocket {
    SocketUnix,
    ArquivoComum,
    LinkSimbolico,
    Outro,
}

#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CandidatoSocketWayland {
    tipo: TipoEntradaSocket,
    uid: u32,
}

#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Clone, PartialEq, Eq)]
struct SondagemRuntimeDir {
    uid_processo: u32,
    uid_diretorio: u32,
    modo_diretorio: u32,
    eh_diretorio_real: bool,
    candidatos: Vec<CandidatoSocketWayland>,
}

#[cfg(any(target_os = "linux", test))]
fn variavel_nao_vazia(valor: Option<&str>) -> bool {
    valor.is_some_and(|v| !v.trim().is_empty())
}

#[cfg(any(target_os = "linux", test))]
fn decidir_sessao_linux(
    env: AmbienteSessao<'_>,
    sondagem: Option<&SondagemRuntimeDir>,
) -> DeteccaoSessao {
    if variavel_nao_vazia(env.wayland_display)
        || env
            .xdg_session_type
            .is_some_and(|tipo| tipo.trim().eq_ignore_ascii_case("wayland"))
    {
        return DeteccaoSessao {
            sessao: SessaoGrafica::Wayland,
            origem: OrigemDeteccaoSessao::Env,
        };
    }

    if variavel_nao_vazia(env.display) {
        return DeteccaoSessao {
            sessao: SessaoGrafica::X11,
            origem: OrigemDeteccaoSessao::Env,
        };
    }

    if let Some(dir) = sondagem
        && dir.eh_diretorio_real
        && (dir.modo_diretorio & 0o777) == 0o700
        && dir.uid_diretorio == dir.uid_processo
        && dir.candidatos.iter().any(|c| {
            c.tipo == TipoEntradaSocket::SocketUnix
                && c.uid == dir.uid_processo
                && c.uid == dir.uid_diretorio
        })
    {
        return DeteccaoSessao {
            sessao: SessaoGrafica::Wayland,
            origem: OrigemDeteccaoSessao::SocketRuntimeDir,
        };
    }

    DeteccaoSessao {
        sessao: SessaoGrafica::Nenhuma,
        origem: OrigemDeteccaoSessao::Nenhum,
    }
}

#[cfg(target_os = "linux")]
fn uid_processo_em(caminho_proc: &Path) -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(caminho_proc).ok().map(|m| m.uid())
}

#[cfg(target_os = "linux")]
fn uid_processo_atual() -> Option<u32> {
    uid_processo_em(Path::new("/proc/self"))
}

#[cfg(target_os = "linux")]
fn classificar_entrada_unix(meta: &std::fs::Metadata) -> TipoEntradaSocket {
    use std::os::unix::fs::FileTypeExt;
    let ft = meta.file_type();
    if ft.is_symlink() {
        TipoEntradaSocket::LinkSimbolico
    } else if ft.is_socket() {
        TipoEntradaSocket::SocketUnix
    } else if ft.is_file() {
        TipoEntradaSocket::ArquivoComum
    } else {
        TipoEntradaSocket::Outro
    }
}

#[cfg(target_os = "linux")]
fn sondar_runtime_dir_em_com_uid(
    dir: &Path,
    uid_processo: Option<u32>,
) -> Option<SondagemRuntimeDir> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    let uid_processo = uid_processo?;
    let meta_dir = std::fs::symlink_metadata(dir).ok()?;
    let eh_diretorio_real = meta_dir.file_type().is_dir();
    let modo_diretorio = meta_dir.permissions().mode() & 0o777;
    let uid_diretorio = meta_dir.uid();

    let mut candidatos = Vec::new();
    if eh_diretorio_real && modo_diretorio == 0o700 && uid_diretorio == uid_processo {
        for n in 0..=9 {
            let caminho = dir.join(format!("wayland-{n}"));
            if let Ok(meta) = std::fs::symlink_metadata(&caminho) {
                candidatos.push(CandidatoSocketWayland {
                    tipo: classificar_entrada_unix(&meta),
                    uid: meta.uid(),
                });
            }
        }
    }

    Some(SondagemRuntimeDir {
        uid_processo,
        uid_diretorio,
        modo_diretorio,
        eh_diretorio_real,
        candidatos,
    })
}

#[cfg(target_os = "linux")]
fn sondar_runtime_dir_em(dir: &Path) -> Option<SondagemRuntimeDir> {
    sondar_runtime_dir_em_com_uid(dir, uid_processo_atual())
}

#[cfg(target_os = "linux")]
fn sondar_runtime_dir_atual() -> Option<SondagemRuntimeDir> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")?;
    if dir.is_empty() {
        return None;
    }
    sondar_runtime_dir_em(Path::new(&dir))
}

#[cfg(target_os = "linux")]
fn validar_socket_dbus_em_com_uid(dir: &Path, uid_processo: Option<u32>) -> Option<PathBuf> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    let uid_processo = uid_processo?;
    let meta_dir = std::fs::symlink_metadata(dir).ok()?;
    if !meta_dir.file_type().is_dir() || (meta_dir.permissions().mode() & 0o777) != 0o700 {
        return None;
    }
    let uid_diretorio = meta_dir.uid();
    if uid_diretorio != uid_processo {
        return None;
    }

    let caminho_bus = dir.join("bus");
    let meta_bus = std::fs::symlink_metadata(&caminho_bus).ok()?;
    if classificar_entrada_unix(&meta_bus) != TipoEntradaSocket::SocketUnix {
        return None;
    }
    if meta_bus.uid() != uid_diretorio || meta_bus.uid() != uid_processo {
        return None;
    }
    Some(caminho_bus)
}

#[cfg(target_os = "linux")]
fn validar_socket_dbus_em(dir: &Path) -> Option<PathBuf> {
    validar_socket_dbus_em_com_uid(dir, uid_processo_atual())
}

/// Detecta a sessão gráfica atual e informa se veio de variáveis de ambiente,
/// de socket em `XDG_RUNTIME_DIR` ou se nenhuma sessão foi encontrada.
pub fn detectar_sessao_grafica() -> DeteccaoSessao {
    #[cfg(target_os = "linux")]
    {
        let xdg = std::env::var("XDG_SESSION_TYPE").ok();
        let wayland = std::env::var("WAYLAND_DISPLAY").ok();
        let display = std::env::var("DISPLAY").ok();
        let gdk = std::env::var("GDK_BACKEND").ok();
        let env = AmbienteSessao {
            xdg_session_type: xdg.as_deref(),
            wayland_display: wayland.as_deref(),
            display: display.as_deref(),
            _gdk_backend: gdk.as_deref(),
        };
        let precisa_sondar = !variavel_nao_vazia(env.wayland_display)
            && !env
                .xdg_session_type
                .is_some_and(|tipo| tipo.trim().eq_ignore_ascii_case("wayland"))
            && !variavel_nao_vazia(env.display);
        let sondagem = if precisa_sondar {
            sondar_runtime_dir_atual()
        } else {
            None
        };
        decidir_sessao_linux(env, sondagem.as_ref())
    }
    #[cfg(not(target_os = "linux"))]
    {
        DeteccaoSessao {
            sessao: SessaoGrafica::Nenhuma,
            origem: OrigemDeteccaoSessao::Nenhum,
        }
    }
}

/// Retorna `true` se o ambiente Linux atual estiver em sessão Wayland,
/// por variáveis de ambiente ou por socket válido em `XDG_RUNTIME_DIR`.
pub fn sessao_wayland() -> bool {
    detectar_sessao_grafica().sessao == SessaoGrafica::Wayland
}

/// Caminho padrão `<config_dir>/decklume/portal-teclado.token`.
pub fn caminho_token_portal_padrao() -> Result<PathBuf, ErroArmazenamento> {
    caminho_em_config_dir(NOME_ARQUIVO_TOKEN_PORTAL)
}

/// Token opaco de restauração do portal RemoteDesktop (nunca exposto em `Debug` ou logs).
#[derive(Clone, PartialEq, Eq)]
pub struct TokenRestauracao(String);

impl TokenRestauracao {
    /// Valida e encapsula o token recebido do portal ou lido do disco.
    pub fn novo(valor: impl Into<String>) -> Option<Self> {
        let texto = valor.into();
        let limpo = texto.trim().to_owned();
        if limpo.is_empty()
            || limpo.len() > TAMANHO_MAXIMO_TOKEN_PORTAL
            || limpo.chars().any(char::is_control)
        {
            return None;
        }
        Some(Self(limpo))
    }

    pub(crate) fn como_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for TokenRestauracao {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TokenRestauracao([oculto])")
    }
}

/// Armazena o token de restauração reaproveitando `persistencia::gravar_atomico` (`0700`/`0600`).
pub struct ArmazenamentoTokenPortal {
    caminho: PathBuf,
}

impl fmt::Debug for ArmazenamentoTokenPortal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ArmazenamentoTokenPortal")
            .field("arquivo", &NOME_ARQUIVO_TOKEN_PORTAL)
            .finish()
    }
}

impl ArmazenamentoTokenPortal {
    pub fn new(caminho: PathBuf) -> Self {
        Self { caminho }
    }

    pub fn caminho(&self) -> &Path {
        &self.caminho
    }

    pub fn ler(&self) -> Option<TokenRestauracao> {
        let conteudo = std::fs::read_to_string(&self.caminho).ok()?;
        TokenRestauracao::novo(conteudo)
    }

    pub fn salvar(&self, token: &TokenRestauracao) -> Result<(), ErroArmazenamento> {
        gravar_atomico(&self.caminho, token.como_str())
    }

    pub fn apagar(&self) {
        if let Err(erro) = std::fs::remove_file(&self.caminho)
            && erro.kind() != ErrorKind::NotFound
        {
            tracing::warn!("não foi possível remover token de restauração inválido do portal");
        }
    }
}

/// Converte uma `TeclaFisica` no keysym X11 correspondente (`i32`, conforme API do portal).
pub fn keysym_de_tecla_fisica(tecla: TeclaFisica) -> i32 {
    match tecla {
        TeclaFisica::Modificador(ModificadorTecla::Ctrl) => 0xffe3,
        TeclaFisica::Modificador(ModificadorTecla::Alt) => 0xffe9,
        TeclaFisica::Modificador(ModificadorTecla::Shift) => 0xffe1,
        TeclaFisica::Modificador(ModificadorTecla::Super) => 0xffeb,
        TeclaFisica::Tecla(t) => match t {
            TeclaAtalho::A => 0x0061,
            TeclaAtalho::B => 0x0062,
            TeclaAtalho::C => 0x0063,
            TeclaAtalho::D => 0x0064,
            TeclaAtalho::E => 0x0065,
            TeclaAtalho::F => 0x0066,
            TeclaAtalho::G => 0x0067,
            TeclaAtalho::H => 0x0068,
            TeclaAtalho::I => 0x0069,
            TeclaAtalho::J => 0x006a,
            TeclaAtalho::K => 0x006b,
            TeclaAtalho::L => 0x006c,
            TeclaAtalho::M => 0x006d,
            TeclaAtalho::N => 0x006e,
            TeclaAtalho::O => 0x006f,
            TeclaAtalho::P => 0x0070,
            TeclaAtalho::Q => 0x0071,
            TeclaAtalho::R => 0x0072,
            TeclaAtalho::S => 0x0073,
            TeclaAtalho::T => 0x0074,
            TeclaAtalho::U => 0x0075,
            TeclaAtalho::V => 0x0076,
            TeclaAtalho::W => 0x0077,
            TeclaAtalho::X => 0x0078,
            TeclaAtalho::Y => 0x0079,
            TeclaAtalho::Z => 0x007a,
            TeclaAtalho::D0 => 0x0030,
            TeclaAtalho::D1 => 0x0031,
            TeclaAtalho::D2 => 0x0032,
            TeclaAtalho::D3 => 0x0033,
            TeclaAtalho::D4 => 0x0034,
            TeclaAtalho::D5 => 0x0035,
            TeclaAtalho::D6 => 0x0036,
            TeclaAtalho::D7 => 0x0037,
            TeclaAtalho::D8 => 0x0038,
            TeclaAtalho::D9 => 0x0039,
            TeclaAtalho::F1 => 0xffbe,
            TeclaAtalho::F2 => 0xffbf,
            TeclaAtalho::F3 => 0xffc0,
            TeclaAtalho::F4 => 0xffc1,
            TeclaAtalho::F5 => 0xffc2,
            TeclaAtalho::F6 => 0xffc3,
            TeclaAtalho::F7 => 0xffc4,
            TeclaAtalho::F8 => 0xffc5,
            TeclaAtalho::F9 => 0xffc6,
            TeclaAtalho::F10 => 0xffc7,
            TeclaAtalho::F11 => 0xffc8,
            TeclaAtalho::F12 => 0xffc9,
            TeclaAtalho::F13 => 0xffca,
            TeclaAtalho::F14 => 0xffcb,
            TeclaAtalho::F15 => 0xffcc,
            TeclaAtalho::F16 => 0xffcd,
            TeclaAtalho::F17 => 0xffce,
            TeclaAtalho::F18 => 0xffcf,
            TeclaAtalho::F19 => 0xffd0,
            TeclaAtalho::F20 => 0xffd1,
            TeclaAtalho::F21 => 0xffd2,
            TeclaAtalho::F22 => 0xffd3,
            TeclaAtalho::F23 => 0xffd4,
            TeclaAtalho::F24 => 0xffd5,
            TeclaAtalho::Enter => 0xff0d,
            TeclaAtalho::Esc => 0xff1b,
            TeclaAtalho::Tab => 0xff09,
            TeclaAtalho::Espaco => 0x0020,
            TeclaAtalho::Backspace => 0xff08,
            TeclaAtalho::Delete => 0xffff,
            TeclaAtalho::Insert => 0xff63,
            TeclaAtalho::Home => 0xff50,
            TeclaAtalho::End => 0xff57,
            TeclaAtalho::PageUp => 0xff55,
            TeclaAtalho::PageDown => 0xff56,
            TeclaAtalho::Cima => 0xff52,
            TeclaAtalho::Baixo => 0xff54,
            TeclaAtalho::Esquerda => 0xff51,
            TeclaAtalho::Direita => 0xff53,
            TeclaAtalho::PrintScreen => 0xff61,
        },
    }
}

/// Erro interno de abertura de sessão do portal RemoteDesktop.
#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ErroAberturaPortal {
    PortalAusente,
    NegadoPeloUsuario,
    TokenRecusadoOuFalha,
}

#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Clone, PartialEq, Eq)]
struct ErroDetalhadoAbertura {
    tipo: ErroAberturaPortal,
    motivo: MotivoFalhaTeclado,
    detalhe: Option<String>,
}

#[cfg(any(target_os = "linux", test))]
struct SessaoAberta<S> {
    sessao: S,
    novo_token: Option<TokenRestauracao>,
}

#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Clone, Copy)]
struct PrazosPortal {
    abertura: Duration,
    envio: Duration,
    soltura: Duration,
}

#[cfg(any(target_os = "linux", test))]
impl Default for PrazosPortal {
    fn default() -> Self {
        Self {
            abertura: PRAZO_ABERTURA_PORTAL,
            envio: PRAZO_ENVIO_PORTAL,
            soltura: PRAZO_SOLTURA_PORTAL,
        }
    }
}

#[cfg(any(target_os = "linux", test))]
trait ClientePortal: Send + 'static {
    type Sessao: Send;

    fn abrir_sessao(
        &mut self,
        token: Option<&str>,
    ) -> impl std::future::Future<Output = Result<SessaoAberta<Self::Sessao>, ErroDetalhadoAbertura>>
    + Send;

    fn sessao_encerrada(sessao: &Self::Sessao) -> bool;

    fn enviar_keysym(
        &self,
        sessao: &Self::Sessao,
        keysym: i32,
        pressionada: bool,
    ) -> impl std::future::Future<Output = Result<(), ErroTeclado>> + Send;

    fn fechar_sessao(&self, sessao: Self::Sessao) -> impl std::future::Future<Output = ()> + Send;
}

#[cfg(any(target_os = "linux", test))]
struct PedidoPortal {
    atalho: Atalho,
    resposta: std::sync::mpsc::SyncSender<Result<(), ErroTeclado>>,
    dispatch: tracing::Dispatch,
}

/// Gerencia a sessão persistente do portal RemoteDesktop em uma thread dedicada e longeva
/// com runtime Tokio próprio, evitando qualquer `Handle::block_on` em threads do runtime chamador.
#[cfg(any(target_os = "linux", test))]
struct InjetorPortal {
    tx: tokio::sync::mpsc::UnboundedSender<PedidoPortal>,
    prazos: PrazosPortal,
    falha_tx: Arc<watch::Sender<EstadoFalhaTeclado>>,
}

#[cfg(any(target_os = "linux", test))]
impl InjetorPortal {
    fn novo<C: ClientePortal>(
        cliente: C,
        tokens: ArmazenamentoTokenPortal,
        falha_tx: Arc<watch::Sender<EstadoFalhaTeclado>>,
    ) -> Result<Self, std::io::Error> {
        Self::novo_com_prazos(cliente, tokens, PrazosPortal::default(), falha_tx)
    }

    fn novo_com_prazos<C: ClientePortal>(
        cliente: C,
        tokens: ArmazenamentoTokenPortal,
        prazos: PrazosPortal,
        falha_tx: Arc<watch::Sender<EstadoFalhaTeclado>>,
    ) -> Result<Self, std::io::Error> {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let falha_loop = Arc::clone(&falha_tx);
        std::thread::Builder::new()
            .name("decklume-portal".to_owned())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(rt) => rt,
                    Err(erro) => {
                        registrar_falha_injetor(
                            MotivoFalhaTeclado::CanalPortalEncerrado,
                            Some(&erro.to_string()),
                            None,
                        );
                        publicar_falha(&falha_loop, Some(MotivoFalhaTeclado::CanalPortalEncerrado));
                        return;
                    }
                };
                runtime.block_on(executar_loop_portal(
                    cliente, tokens, prazos, rx, falha_loop,
                ));
            })?;
        Ok(Self {
            tx,
            prazos,
            falha_tx,
        })
    }
}

#[cfg(any(target_os = "linux", test))]
fn logar_no_dispatch(
    dispatch: &tracing::Dispatch,
    motivo: MotivoFalhaTeclado,
    detalhe: Option<&str>,
    token: Option<&str>,
) {
    tracing::dispatcher::with_default(dispatch, || {
        registrar_falha_injetor(motivo, detalhe, token);
    });
}

#[cfg(any(target_os = "linux", test))]
async fn executar_loop_portal<C: ClientePortal>(
    mut cliente: C,
    tokens: ArmazenamentoTokenPortal,
    prazos: PrazosPortal,
    mut rx: tokio::sync::mpsc::UnboundedReceiver<PedidoPortal>,
    falha_tx: Arc<watch::Sender<EstadoFalhaTeclado>>,
) {
    let mut sessao: Option<C::Sessao> = None;

    while let Some(pedido) = rx.recv().await {
        let mut ultimo_motivo = None;
        let resultado = processar_pedido_portal(
            &mut cliente,
            &tokens,
            prazos,
            &mut sessao,
            &pedido.atalho,
            &pedido.dispatch,
            &mut ultimo_motivo,
        )
        .await;
        match &resultado {
            Ok(()) => publicar_falha(&falha_tx, None),
            Err(_) => {
                if let Some(motivo) = ultimo_motivo {
                    publicar_falha(&falha_tx, Some(motivo));
                }
            }
        }
        let _ = pedido.resposta.send(resultado);
    }

    if let Some(antiga) = sessao.take() {
        let _ = tokio::time::timeout(PRAZO_FECHAMENTO_PORTAL, cliente.fechar_sessao(antiga)).await;
    }
}

#[cfg(any(target_os = "linux", test))]
async fn fechar_sessao_com_prazo<C: ClientePortal>(cliente: &C, sessao: C::Sessao) {
    let _ = tokio::time::timeout(PRAZO_FECHAMENTO_PORTAL, cliente.fechar_sessao(sessao)).await;
}

#[cfg(any(target_os = "linux", test))]
fn salvar_token_se_presente(
    tokens: &ArmazenamentoTokenPortal,
    novo_token: Option<TokenRestauracao>,
    dispatch: &tracing::Dispatch,
) {
    if let Some(token) = novo_token
        && tokens.salvar(&token).is_err()
    {
        tracing::dispatcher::with_default(dispatch, || {
            tracing::warn!("não foi possível salvar o token de restauração do portal de teclado");
        });
    }
}

#[cfg(any(target_os = "linux", test))]
async fn abrir_sessao_com_restauracao<C: ClientePortal>(
    cliente: &mut C,
    tokens: &ArmazenamentoTokenPortal,
    prazos: PrazosPortal,
    dispatch: &tracing::Dispatch,
    ultimo_motivo: &mut Option<MotivoFalhaTeclado>,
) -> Result<C::Sessao, ErroTeclado> {
    let token_salvo = tokens.ler();
    let token_str = token_salvo.as_ref().map(TokenRestauracao::como_str);

    let tentativa =
        match tokio::time::timeout(prazos.abertura, cliente.abrir_sessao(token_str)).await {
            Ok(res) => res,
            Err(_) => {
                *ultimo_motivo = Some(MotivoFalhaTeclado::TempoEsgotado);
                logar_no_dispatch(
                    dispatch,
                    MotivoFalhaTeclado::TempoEsgotado,
                    Some("tempo limite excedido ao abrir sessão do portal"),
                    token_str,
                );
                return Err(ErroTeclado::Indisponivel);
            }
        };

    match tentativa {
        Ok(aberta) => {
            salvar_token_se_presente(tokens, aberta.novo_token, dispatch);
            Ok(aberta.sessao)
        }
        Err(erro) if erro.tipo == ErroAberturaPortal::PortalAusente => {
            *ultimo_motivo = Some(erro.motivo);
            logar_no_dispatch(dispatch, erro.motivo, erro.detalhe.as_deref(), token_str);
            Err(ErroTeclado::Indisponivel)
        }
        Err(erro) if erro.tipo == ErroAberturaPortal::NegadoPeloUsuario => {
            *ultimo_motivo = Some(erro.motivo);
            logar_no_dispatch(dispatch, erro.motivo, erro.detalhe.as_deref(), token_str);
            if token_salvo.is_some() {
                tokens.apagar();
            }
            Err(ErroTeclado::Indisponivel)
        }
        Err(erro) => {
            *ultimo_motivo = Some(erro.motivo);
            logar_no_dispatch(dispatch, erro.motivo, erro.detalhe.as_deref(), token_str);
            if token_salvo.is_some() {
                tokens.apagar();
                match tokio::time::timeout(prazos.abertura, cliente.abrir_sessao(None)).await {
                    Ok(Ok(aberta)) => {
                        salvar_token_se_presente(tokens, aberta.novo_token, dispatch);
                        Ok(aberta.sessao)
                    }
                    Ok(Err(erro_novo)) => {
                        *ultimo_motivo = Some(erro_novo.motivo);
                        logar_no_dispatch(
                            dispatch,
                            erro_novo.motivo,
                            erro_novo.detalhe.as_deref(),
                            None,
                        );
                        Err(ErroTeclado::Indisponivel)
                    }
                    Err(_) => {
                        *ultimo_motivo = Some(MotivoFalhaTeclado::TempoEsgotado);
                        logar_no_dispatch(
                            dispatch,
                            MotivoFalhaTeclado::TempoEsgotado,
                            Some("tempo limite excedido ao abrir nova sessão do portal"),
                            None,
                        );
                        Err(ErroTeclado::Indisponivel)
                    }
                }
            } else {
                Err(ErroTeclado::Indisponivel)
            }
        }
    }
}

#[cfg(any(target_os = "linux", test))]
async fn soltar_pendentes<C: ClientePortal>(
    cliente: &C,
    sessao: &C::Sessao,
    pressionadas: &mut Vec<TeclaFisica>,
) {
    while let Some(fisica) = pressionadas.last().copied() {
        let ks = keysym_de_tecla_fisica(fisica);
        let _ = cliente.enviar_keysym(sessao, ks, false).await;
        pressionadas.pop();
    }
}

#[cfg(any(target_os = "linux", test))]
async fn enviar_sequencia_em_sessao<C: ClientePortal>(
    cliente: &C,
    sessao: &C::Sessao,
    atalho: &Atalho,
    pressionadas: &mut Vec<TeclaFisica>,
) -> Result<(), (ErroTeclado, bool)> {
    for modificador in atalho.modificadores_canonicos() {
        let fisica = TeclaFisica::Modificador(modificador);
        let ks = keysym_de_tecla_fisica(fisica);
        let ja_pressionou = !pressionadas.is_empty();
        // Registra antes do `.await` para que um timeout no meio do pressionar também solte a tecla.
        pressionadas.push(fisica);
        if let Err(erro) = cliente.enviar_keysym(sessao, ks, true).await {
            pressionadas.pop();
            soltar_pendentes(cliente, sessao, pressionadas).await;
            return Err((erro, ja_pressionou));
        }
    }

    let principal = TeclaFisica::Tecla(atalho.tecla);
    let ks_principal = keysym_de_tecla_fisica(principal);
    let ja_pressionou = !pressionadas.is_empty();
    pressionadas.push(principal);
    if let Err(erro) = cliente.enviar_keysym(sessao, ks_principal, true).await {
        pressionadas.pop();
        soltar_pendentes(cliente, sessao, pressionadas).await;
        return Err((erro, ja_pressionou));
    }

    let mut primeiro_erro = None;
    while let Some(fisica) = pressionadas.last().copied() {
        let ks = keysym_de_tecla_fisica(fisica);
        if let Err(erro) = cliente.enviar_keysym(sessao, ks, false).await
            && primeiro_erro.is_none()
        {
            primeiro_erro = Some(erro);
        }
        pressionadas.pop();
    }

    match primeiro_erro {
        Some(erro) => Err((erro, true)),
        None => Ok(()),
    }
}

#[cfg(any(target_os = "linux", test))]
async fn enviar_sequencia_com_prazo<C: ClientePortal>(
    cliente: &C,
    sessao: &C::Sessao,
    atalho: &Atalho,
    prazos: PrazosPortal,
    dispatch: &tracing::Dispatch,
    mensagem_timeout: &str,
    ultimo_motivo: &mut Option<MotivoFalhaTeclado>,
) -> Result<(), (ErroTeclado, bool)> {
    let mut pressionadas: Vec<TeclaFisica> = Vec::new();
    match tokio::time::timeout(
        prazos.envio,
        enviar_sequencia_em_sessao(cliente, sessao, atalho, &mut pressionadas),
    )
    .await
    {
        Ok(resultado) => resultado,
        Err(_) => {
            *ultimo_motivo = Some(MotivoFalhaTeclado::TempoEsgotado);
            logar_no_dispatch(
                dispatch,
                MotivoFalhaTeclado::TempoEsgotado,
                Some(mensagem_timeout),
                None,
            );
            if !pressionadas.is_empty() {
                let _ = tokio::time::timeout(
                    prazos.soltura,
                    soltar_pendentes(cliente, sessao, &mut pressionadas),
                )
                .await;
            }
            Err((ErroTeclado::FalhaEnvio, true))
        }
    }
}

#[cfg(any(target_os = "linux", test))]
async fn processar_pedido_portal<C: ClientePortal>(
    cliente: &mut C,
    tokens: &ArmazenamentoTokenPortal,
    prazos: PrazosPortal,
    sessao_atual: &mut Option<C::Sessao>,
    atalho: &Atalho,
    dispatch: &tracing::Dispatch,
    ultimo_motivo: &mut Option<MotivoFalhaTeclado>,
) -> Result<(), ErroTeclado> {
    if let Some(atual) = sessao_atual.as_ref()
        && C::sessao_encerrada(atual)
        && let Some(antiga) = sessao_atual.take()
    {
        fechar_sessao_com_prazo(cliente, antiga).await;
    }

    let reutilizada = sessao_atual.is_some();
    if sessao_atual.is_none() {
        let nova =
            abrir_sessao_com_restauracao(cliente, tokens, prazos, dispatch, ultimo_motivo).await?;
        *sessao_atual = Some(nova);
    }

    let envio = match sessao_atual.as_ref() {
        Some(sessao) => {
            enviar_sequencia_com_prazo(
                cliente,
                sessao,
                atalho,
                prazos,
                dispatch,
                "tempo limite excedido ao enviar atalho pelo portal",
                ultimo_motivo,
            )
            .await
        }
        None => return Err(ErroTeclado::Indisponivel),
    };

    match envio {
        Ok(()) => Ok(()),
        Err((erro, ja_pressionou)) => {
            if let Some(antiga) = sessao_atual.take() {
                fechar_sessao_com_prazo(cliente, antiga).await;
            }
            if reutilizada && !ja_pressionou {
                let nova =
                    abrir_sessao_com_restauracao(cliente, tokens, prazos, dispatch, ultimo_motivo)
                        .await?;
                *sessao_atual = Some(nova);
                let reenvio = match sessao_atual.as_ref() {
                    Some(sessao) => {
                        enviar_sequencia_com_prazo(
                            cliente,
                            sessao,
                            atalho,
                            prazos,
                            dispatch,
                            "tempo limite excedido ao reenviar atalho pelo portal",
                            ultimo_motivo,
                        )
                        .await
                    }
                    None => return Err(ErroTeclado::Indisponivel),
                };
                match reenvio {
                    Ok(()) => Ok(()),
                    Err((erro_reenvio, _)) => {
                        if let Some(antiga) = sessao_atual.take() {
                            fechar_sessao_com_prazo(cliente, antiga).await;
                        }
                        Err(erro_reenvio)
                    }
                }
            } else {
                Err(erro)
            }
        }
    }
}

#[cfg(any(target_os = "linux", test))]
impl InjetorTeclas for InjetorPortal {
    fn enviar(&self, atalho: &Atalho) -> Result<(), ErroTeclado> {
        let dispatch = tracing::dispatcher::get_default(Clone::clone);
        let (resp_tx, resp_rx) = std::sync::mpsc::sync_channel(1);
        let pedido = PedidoPortal {
            atalho: atalho.clone(),
            resposta: resp_tx,
            dispatch,
        };
        if self.tx.send(pedido).is_err() {
            registrar_falha_injetor(
                MotivoFalhaTeclado::CanalPortalEncerrado,
                Some("thread dedicada do portal foi encerrada"),
                None,
            );
            publicar_falha(
                &self.falha_tx,
                Some(MotivoFalhaTeclado::CanalPortalEncerrado),
            );
            return Err(ErroTeclado::Indisponivel);
        }
        let limite = self
            .prazos
            .abertura
            .saturating_mul(2)
            .saturating_add(self.prazos.envio.saturating_mul(2))
            .saturating_add(self.prazos.soltura.saturating_mul(2))
            .saturating_add(Duration::from_secs(2));
        match resp_rx.recv_timeout(limite) {
            Ok(resultado) => resultado,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                registrar_falha_injetor(
                    MotivoFalhaTeclado::TempoEsgotado,
                    Some("tempo limite excedido aguardando resposta da thread do portal"),
                    None,
                );
                publicar_falha(&self.falha_tx, Some(MotivoFalhaTeclado::TempoEsgotado));
                Err(ErroTeclado::Indisponivel)
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                registrar_falha_injetor(
                    MotivoFalhaTeclado::CanalPortalEncerrado,
                    Some("canal de resposta do portal foi desconectado"),
                    None,
                );
                publicar_falha(
                    &self.falha_tx,
                    Some(MotivoFalhaTeclado::CanalPortalEncerrado),
                );
                Err(ErroTeclado::Indisponivel)
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod portal_linux {
    use ashpd::Error as AshpdError;
    use ashpd::desktop::remote_desktop::{
        DeviceType, KeyState, RemoteDesktop, SelectDevicesOptions, StartOptions,
    };
    use ashpd::desktop::{PersistMode, ResponseError, Session};

    use super::{
        ClientePortal, ErroAberturaPortal, ErroDetalhadoAbertura, ErroTeclado, MotivoFalhaTeclado,
        SessaoAberta, TokenRestauracao, registrar_falha_injetor,
    };

    pub(super) struct SessaoAshpd {
        proxy: RemoteDesktop,
        sessao: Session<RemoteDesktop>,
    }

    #[derive(Default)]
    pub(super) struct ClienteAshpd {
        conexao: Option<ashpd::zbus::Connection>,
    }

    fn motivo_de_ashpd(erro: &AshpdError) -> MotivoFalhaTeclado {
        match erro {
            AshpdError::Response(ResponseError::Cancelled) => MotivoFalhaTeclado::PortalNegado,
            AshpdError::PortalNotFound(_) => MotivoFalhaTeclado::PortalAusente,
            AshpdError::Zbus(zbus_err) => {
                let texto = zbus_err.to_string();
                if texto.contains("ServiceUnknown") || texto.contains("NameHasNoOwner") {
                    MotivoFalhaTeclado::PortalAusente
                } else {
                    MotivoFalhaTeclado::ZbusErro
                }
            }
            AshpdError::Portal(_) | AshpdError::Response(ResponseError::Other) => {
                MotivoFalhaTeclado::PortalRespostaErro
            }
            _ => MotivoFalhaTeclado::PortalRespostaErro,
        }
    }

    fn classificar_erro_ashpd(erro: &AshpdError) -> ErroDetalhadoAbertura {
        let motivo = motivo_de_ashpd(erro);
        let tipo = match motivo {
            MotivoFalhaTeclado::PortalNegado => ErroAberturaPortal::NegadoPeloUsuario,
            MotivoFalhaTeclado::PortalAusente => ErroAberturaPortal::PortalAusente,
            _ => ErroAberturaPortal::TokenRecusadoOuFalha,
        };
        ErroDetalhadoAbertura {
            tipo,
            motivo,
            detalhe: Some(erro.to_string()),
        }
    }

    impl ClienteAshpd {
        async fn obter_conexao(
            &mut self,
        ) -> Result<ashpd::zbus::Connection, ErroDetalhadoAbertura> {
            if let Some(existente) = self.conexao.as_ref() {
                return Ok(existente.clone());
            }
            let tem_endereco_env = std::env::var("DBUS_SESSION_BUS_ADDRESS")
                .ok()
                .is_some_and(|v| !v.trim().is_empty());
            let resultado = if tem_endereco_env {
                ashpd::zbus::Connection::session().await
            } else {
                let dir = std::env::var_os("XDG_RUNTIME_DIR");
                let caminho_bus = dir
                    .as_deref()
                    .filter(|v| !v.is_empty())
                    .and_then(|v| super::validar_socket_dbus_em(std::path::Path::new(v)));
                let Some(caminho_bus) = caminho_bus else {
                    return Err(ErroDetalhadoAbertura {
                        tipo: ErroAberturaPortal::PortalAusente,
                        motivo: MotivoFalhaTeclado::ZbusErro,
                        detalhe: Some("barramento D-Bus da sessão indisponível".to_owned()),
                    });
                };
                let endereco = ashpd::zbus::Address::new(ashpd::zbus::address::Transport::Unix(
                    ashpd::zbus::address::transport::Unix::new(
                        ashpd::zbus::address::transport::UnixSocket::File(caminho_bus),
                    ),
                ));
                ashpd::zbus::connection::Builder::address(endereco)
                    .build()
                    .await
            };
            let nova = resultado.map_err(|erro| {
                let texto = erro.to_string();
                let motivo = if texto.contains("ServiceUnknown") || texto.contains("NameHasNoOwner")
                {
                    MotivoFalhaTeclado::PortalAusente
                } else {
                    MotivoFalhaTeclado::ZbusErro
                };
                ErroDetalhadoAbertura {
                    tipo: if motivo == MotivoFalhaTeclado::PortalAusente {
                        ErroAberturaPortal::PortalAusente
                    } else {
                        ErroAberturaPortal::TokenRecusadoOuFalha
                    },
                    motivo,
                    detalhe: Some(texto),
                }
            })?;
            self.conexao = Some(nova.clone());
            Ok(nova)
        }
    }

    impl ClientePortal for ClienteAshpd {
        type Sessao = SessaoAshpd;

        async fn abrir_sessao(
            &mut self,
            token: Option<&str>,
        ) -> Result<SessaoAberta<Self::Sessao>, ErroDetalhadoAbertura> {
            let conexao = self.obter_conexao().await?;
            let proxy = RemoteDesktop::with_connection(conexao)
                .await
                .map_err(|erro| {
                    if matches!(erro, AshpdError::Zbus(_)) {
                        self.conexao = None;
                    }
                    classificar_erro_ashpd(&erro)
                })?;
            let sessao = proxy
                .create_session(Default::default())
                .await
                .map_err(|e| {
                    if matches!(e, AshpdError::Zbus(_)) {
                        self.conexao = None;
                    }
                    classificar_erro_ashpd(&e)
                })?;

            let mut opcoes = SelectDevicesOptions::default()
                .set_devices(DeviceType::KEYBOARD)
                .set_persist_mode(PersistMode::ExplicitlyRevoked);
            if let Some(t) = token {
                opcoes = opcoes.set_restore_token(t);
            }

            match proxy.select_devices(&sessao, opcoes).await {
                Ok(req) => {
                    if let Err(erro) = req.response() {
                        let _ = sessao.close().await;
                        return Err(classificar_erro_ashpd(&erro));
                    }
                }
                Err(erro) => {
                    let _ = sessao.close().await;
                    if matches!(erro, AshpdError::Zbus(_)) {
                        self.conexao = None;
                    }
                    return Err(classificar_erro_ashpd(&erro));
                }
            }

            let resposta = match proxy.start(&sessao, None, StartOptions::default()).await {
                Ok(req) => match req.response() {
                    Ok(resp) => resp,
                    Err(erro) => {
                        let _ = sessao.close().await;
                        return Err(classificar_erro_ashpd(&erro));
                    }
                },
                Err(erro) => {
                    let _ = sessao.close().await;
                    if matches!(erro, AshpdError::Zbus(_)) {
                        self.conexao = None;
                    }
                    return Err(classificar_erro_ashpd(&erro));
                }
            };

            if !resposta.devices().contains(DeviceType::KEYBOARD) {
                let _ = sessao.close().await;
                return Err(if token.is_some() {
                    ErroDetalhadoAbertura {
                        tipo: ErroAberturaPortal::TokenRecusadoOuFalha,
                        motivo: MotivoFalhaTeclado::PortalRespostaErro,
                        detalhe: Some(
                            "sessão restaurada não concedeu dispositivo de teclado".to_owned(),
                        ),
                    }
                } else {
                    ErroDetalhadoAbertura {
                        tipo: ErroAberturaPortal::NegadoPeloUsuario,
                        motivo: MotivoFalhaTeclado::PortalNegado,
                        detalhe: Some(
                            "dispositivo de teclado não concedido pelo portal".to_owned(),
                        ),
                    }
                });
            }

            let novo_token = resposta.restore_token().and_then(TokenRestauracao::novo);
            Ok(SessaoAberta {
                sessao: SessaoAshpd { proxy, sessao },
                novo_token,
            })
        }

        fn sessao_encerrada(_sessao: &Self::Sessao) -> bool {
            false
        }

        async fn enviar_keysym(
            &self,
            sessao: &Self::Sessao,
            keysym: i32,
            pressionada: bool,
        ) -> Result<(), ErroTeclado> {
            let estado = if pressionada {
                KeyState::Pressed
            } else {
                KeyState::Released
            };
            sessao
                .proxy
                .notify_keyboard_keysym(&sessao.sessao, keysym, estado, Default::default())
                .await
                .map_err(|erro| {
                    registrar_falha_injetor(motivo_de_ashpd(&erro), Some(&erro.to_string()), None);
                    ErroTeclado::FalhaEnvio
                })
        }

        async fn fechar_sessao(&self, sessao: Self::Sessao) {
            let _ = sessao.sessao.close().await;
        }
    }
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
mod enigo_backend {
    use enigo::{Direction, Enigo, Key, Keyboard, Settings};

    use super::{DispositivoTeclado, ErroTeclado, TeclaFisica, executar_sequencia_sincrona};
    use crate::layout::{Atalho, ModificadorTecla, TeclaAtalho};

    struct EnigoDispositivo(Enigo);

    impl DispositivoTeclado for EnigoDispositivo {
        fn pressionar(&mut self, tecla: TeclaFisica) -> Result<(), ErroTeclado> {
            self.0
                .key(tecla_para_enigo(tecla), Direction::Press)
                .map_err(|erro| {
                    super::registrar_falha_injetor(
                        super::MotivoFalhaTeclado::EnigoFalhou,
                        Some(&erro.to_string()),
                        None,
                    );
                    ErroTeclado::FalhaEnvio
                })
        }

        fn soltar(&mut self, tecla: TeclaFisica) -> Result<(), ErroTeclado> {
            self.0
                .key(tecla_para_enigo(tecla), Direction::Release)
                .map_err(|erro| {
                    super::registrar_falha_injetor(
                        super::MotivoFalhaTeclado::EnigoFalhou,
                        Some(&erro.to_string()),
                        None,
                    );
                    ErroTeclado::FalhaEnvio
                })
        }
    }

    pub(super) fn enviar_com_enigo(
        atalho: &Atalho,
    ) -> Result<(), (ErroTeclado, super::MotivoFalhaTeclado)> {
        let enigo = Enigo::new(&Settings::default()).map_err(|erro| {
            #[cfg(target_os = "linux")]
            let (motivo, detalhe) = if std::env::var("DISPLAY")
                .ok()
                .is_none_or(|v| v.trim().is_empty())
            {
                (
                    super::MotivoFalhaTeclado::SemSessaoGrafica,
                    super::MSG_SEM_SESSAO_GRAFICA.to_owned(),
                )
            } else {
                (super::MotivoFalhaTeclado::EnigoFalhou, erro.to_string())
            };
            #[cfg(not(target_os = "linux"))]
            let (motivo, detalhe) = (super::MotivoFalhaTeclado::EnigoFalhou, erro.to_string());
            super::registrar_falha_injetor(motivo, Some(&detalhe), None);
            (ErroTeclado::Indisponivel, motivo)
        })?;
        let mut dispositivo = EnigoDispositivo(enigo);
        executar_sequencia_sincrona(&mut dispositivo, atalho)
            .map_err(|erro| (erro, super::MotivoFalhaTeclado::EnigoFalhou))
    }

    fn tecla_para_enigo(tecla: TeclaFisica) -> Key {
        match tecla {
            TeclaFisica::Modificador(ModificadorTecla::Ctrl) => Key::Control,
            TeclaFisica::Modificador(ModificadorTecla::Alt) => Key::Alt,
            TeclaFisica::Modificador(ModificadorTecla::Shift) => Key::Shift,
            TeclaFisica::Modificador(ModificadorTecla::Super) => Key::Meta,
            TeclaFisica::Tecla(t) => tecla_atalho_para_enigo(t),
        }
    }

    fn tecla_atalho_para_enigo(tecla: TeclaAtalho) -> Key {
        match tecla {
            #[cfg(target_os = "windows")]
            TeclaAtalho::A => Key::A,
            #[cfg(target_os = "windows")]
            TeclaAtalho::B => Key::B,
            #[cfg(target_os = "windows")]
            TeclaAtalho::C => Key::C,
            #[cfg(target_os = "windows")]
            TeclaAtalho::D => Key::D,
            #[cfg(target_os = "windows")]
            TeclaAtalho::E => Key::E,
            #[cfg(target_os = "windows")]
            TeclaAtalho::F => Key::F,
            #[cfg(target_os = "windows")]
            TeclaAtalho::G => Key::G,
            #[cfg(target_os = "windows")]
            TeclaAtalho::H => Key::H,
            #[cfg(target_os = "windows")]
            TeclaAtalho::I => Key::I,
            #[cfg(target_os = "windows")]
            TeclaAtalho::J => Key::J,
            #[cfg(target_os = "windows")]
            TeclaAtalho::K => Key::K,
            #[cfg(target_os = "windows")]
            TeclaAtalho::L => Key::L,
            #[cfg(target_os = "windows")]
            TeclaAtalho::M => Key::M,
            #[cfg(target_os = "windows")]
            TeclaAtalho::N => Key::N,
            #[cfg(target_os = "windows")]
            TeclaAtalho::O => Key::O,
            #[cfg(target_os = "windows")]
            TeclaAtalho::P => Key::P,
            #[cfg(target_os = "windows")]
            TeclaAtalho::Q => Key::Q,
            #[cfg(target_os = "windows")]
            TeclaAtalho::R => Key::R,
            #[cfg(target_os = "windows")]
            TeclaAtalho::S => Key::S,
            #[cfg(target_os = "windows")]
            TeclaAtalho::T => Key::T,
            #[cfg(target_os = "windows")]
            TeclaAtalho::U => Key::U,
            #[cfg(target_os = "windows")]
            TeclaAtalho::V => Key::V,
            #[cfg(target_os = "windows")]
            TeclaAtalho::W => Key::W,
            #[cfg(target_os = "windows")]
            TeclaAtalho::X => Key::X,
            #[cfg(target_os = "windows")]
            TeclaAtalho::Y => Key::Y,
            #[cfg(target_os = "windows")]
            TeclaAtalho::Z => Key::Z,
            #[cfg(target_os = "windows")]
            TeclaAtalho::D0 => Key::Num0,
            #[cfg(target_os = "windows")]
            TeclaAtalho::D1 => Key::Num1,
            #[cfg(target_os = "windows")]
            TeclaAtalho::D2 => Key::Num2,
            #[cfg(target_os = "windows")]
            TeclaAtalho::D3 => Key::Num3,
            #[cfg(target_os = "windows")]
            TeclaAtalho::D4 => Key::Num4,
            #[cfg(target_os = "windows")]
            TeclaAtalho::D5 => Key::Num5,
            #[cfg(target_os = "windows")]
            TeclaAtalho::D6 => Key::Num6,
            #[cfg(target_os = "windows")]
            TeclaAtalho::D7 => Key::Num7,
            #[cfg(target_os = "windows")]
            TeclaAtalho::D8 => Key::Num8,
            #[cfg(target_os = "windows")]
            TeclaAtalho::D9 => Key::Num9,
            #[cfg(target_os = "linux")]
            TeclaAtalho::A => Key::Unicode('a'),
            #[cfg(target_os = "linux")]
            TeclaAtalho::B => Key::Unicode('b'),
            #[cfg(target_os = "linux")]
            TeclaAtalho::C => Key::Unicode('c'),
            #[cfg(target_os = "linux")]
            TeclaAtalho::D => Key::Unicode('d'),
            #[cfg(target_os = "linux")]
            TeclaAtalho::E => Key::Unicode('e'),
            #[cfg(target_os = "linux")]
            TeclaAtalho::F => Key::Unicode('f'),
            #[cfg(target_os = "linux")]
            TeclaAtalho::G => Key::Unicode('g'),
            #[cfg(target_os = "linux")]
            TeclaAtalho::H => Key::Unicode('h'),
            #[cfg(target_os = "linux")]
            TeclaAtalho::I => Key::Unicode('i'),
            #[cfg(target_os = "linux")]
            TeclaAtalho::J => Key::Unicode('j'),
            #[cfg(target_os = "linux")]
            TeclaAtalho::K => Key::Unicode('k'),
            #[cfg(target_os = "linux")]
            TeclaAtalho::L => Key::Unicode('l'),
            #[cfg(target_os = "linux")]
            TeclaAtalho::M => Key::Unicode('m'),
            #[cfg(target_os = "linux")]
            TeclaAtalho::N => Key::Unicode('n'),
            #[cfg(target_os = "linux")]
            TeclaAtalho::O => Key::Unicode('o'),
            #[cfg(target_os = "linux")]
            TeclaAtalho::P => Key::Unicode('p'),
            #[cfg(target_os = "linux")]
            TeclaAtalho::Q => Key::Unicode('q'),
            #[cfg(target_os = "linux")]
            TeclaAtalho::R => Key::Unicode('r'),
            #[cfg(target_os = "linux")]
            TeclaAtalho::S => Key::Unicode('s'),
            #[cfg(target_os = "linux")]
            TeclaAtalho::T => Key::Unicode('t'),
            #[cfg(target_os = "linux")]
            TeclaAtalho::U => Key::Unicode('u'),
            #[cfg(target_os = "linux")]
            TeclaAtalho::V => Key::Unicode('v'),
            #[cfg(target_os = "linux")]
            TeclaAtalho::W => Key::Unicode('w'),
            #[cfg(target_os = "linux")]
            TeclaAtalho::X => Key::Unicode('x'),
            #[cfg(target_os = "linux")]
            TeclaAtalho::Y => Key::Unicode('y'),
            #[cfg(target_os = "linux")]
            TeclaAtalho::Z => Key::Unicode('z'),
            #[cfg(target_os = "linux")]
            TeclaAtalho::D0 => Key::Unicode('0'),
            #[cfg(target_os = "linux")]
            TeclaAtalho::D1 => Key::Unicode('1'),
            #[cfg(target_os = "linux")]
            TeclaAtalho::D2 => Key::Unicode('2'),
            #[cfg(target_os = "linux")]
            TeclaAtalho::D3 => Key::Unicode('3'),
            #[cfg(target_os = "linux")]
            TeclaAtalho::D4 => Key::Unicode('4'),
            #[cfg(target_os = "linux")]
            TeclaAtalho::D5 => Key::Unicode('5'),
            #[cfg(target_os = "linux")]
            TeclaAtalho::D6 => Key::Unicode('6'),
            #[cfg(target_os = "linux")]
            TeclaAtalho::D7 => Key::Unicode('7'),
            #[cfg(target_os = "linux")]
            TeclaAtalho::D8 => Key::Unicode('8'),
            #[cfg(target_os = "linux")]
            TeclaAtalho::D9 => Key::Unicode('9'),
            TeclaAtalho::F1 => Key::F1,
            TeclaAtalho::F2 => Key::F2,
            TeclaAtalho::F3 => Key::F3,
            TeclaAtalho::F4 => Key::F4,
            TeclaAtalho::F5 => Key::F5,
            TeclaAtalho::F6 => Key::F6,
            TeclaAtalho::F7 => Key::F7,
            TeclaAtalho::F8 => Key::F8,
            TeclaAtalho::F9 => Key::F9,
            TeclaAtalho::F10 => Key::F10,
            TeclaAtalho::F11 => Key::F11,
            TeclaAtalho::F12 => Key::F12,
            TeclaAtalho::F13 => Key::F13,
            TeclaAtalho::F14 => Key::F14,
            TeclaAtalho::F15 => Key::F15,
            TeclaAtalho::F16 => Key::F16,
            TeclaAtalho::F17 => Key::F17,
            TeclaAtalho::F18 => Key::F18,
            TeclaAtalho::F19 => Key::F19,
            TeclaAtalho::F20 => Key::F20,
            TeclaAtalho::F21 => Key::F21,
            TeclaAtalho::F22 => Key::F22,
            TeclaAtalho::F23 => Key::F23,
            TeclaAtalho::F24 => Key::F24,
            TeclaAtalho::Enter => Key::Return,
            TeclaAtalho::Esc => Key::Escape,
            TeclaAtalho::Tab => Key::Tab,
            TeclaAtalho::Espaco => Key::Space,
            TeclaAtalho::Backspace => Key::Backspace,
            TeclaAtalho::Delete => Key::Delete,
            TeclaAtalho::Insert => Key::Insert,
            TeclaAtalho::Home => Key::Home,
            TeclaAtalho::End => Key::End,
            TeclaAtalho::PageUp => Key::PageUp,
            TeclaAtalho::PageDown => Key::PageDown,
            TeclaAtalho::Cima => Key::UpArrow,
            TeclaAtalho::Baixo => Key::DownArrow,
            TeclaAtalho::Esquerda => Key::LeftArrow,
            TeclaAtalho::Direita => Key::RightArrow,
            TeclaAtalho::PrintScreen => Key::PrintScr,
        }
    }
}

struct GuardaOcupado<'a>(&'a AtomicBool);

impl Drop for GuardaOcupado<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// Injetor real do sistema operacional. Nunca abre sessão nem pede permissão na criação.
pub struct InjetorSistema {
    em_andamento: AtomicBool,
    falha_tx: Arc<watch::Sender<EstadoFalhaTeclado>>,
    #[cfg(target_os = "linux")]
    portal: OnceLock<Option<InjetorPortal>>,
}

impl fmt::Debug for InjetorSistema {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InjetorSistema")
            .field("wayland", &sessao_wayland())
            .finish()
    }
}

impl Default for InjetorSistema {
    fn default() -> Self {
        Self::novo()
    }
}

impl InjetorSistema {
    pub fn novo() -> Self {
        registrar_backend_escolhido_uma_vez();
        Self {
            em_andamento: AtomicBool::new(false),
            falha_tx: Arc::new(watch::Sender::new(EstadoFalhaTeclado::default())),
            #[cfg(target_os = "linux")]
            portal: OnceLock::new(),
        }
    }

    /// Retorna o motivo não sensível da última falha do teclado, se houver.
    pub fn ultimo_motivo_falha(&self) -> Option<MotivoFalhaTeclado> {
        self.falha_tx.borrow().motivo
    }

    /// Assina notificações reativas da última falha do teclado.
    pub fn assinar_falhas(&self) -> watch::Receiver<EstadoFalhaTeclado> {
        self.falha_tx.subscribe()
    }

    #[cfg(target_os = "linux")]
    fn obter_portal(&self) -> Result<&InjetorPortal, ErroTeclado> {
        let entrada = self.portal.get_or_init(|| {
            let caminho = match caminho_token_portal_padrao() {
                Ok(caminho) => caminho,
                Err(erro) => {
                    registrar_falha_injetor(
                        MotivoFalhaTeclado::ConfigIndisponivel,
                        Some(&erro.to_string()),
                        None,
                    );
                    publicar_falha(&self.falha_tx, Some(MotivoFalhaTeclado::ConfigIndisponivel));
                    return None;
                }
            };
            match InjetorPortal::novo(
                portal_linux::ClienteAshpd::default(),
                ArmazenamentoTokenPortal::new(caminho),
                Arc::clone(&self.falha_tx),
            ) {
                Ok(portal) => Some(portal),
                Err(erro) => {
                    registrar_falha_injetor(
                        MotivoFalhaTeclado::CanalPortalEncerrado,
                        Some(&erro.to_string()),
                        None,
                    );
                    publicar_falha(
                        &self.falha_tx,
                        Some(MotivoFalhaTeclado::CanalPortalEncerrado),
                    );
                    None
                }
            }
        });
        entrada.as_ref().ok_or(ErroTeclado::Indisponivel)
    }
}

impl InjetorTeclas for InjetorSistema {
    fn enviar(&self, atalho: &Atalho) -> Result<(), ErroTeclado> {
        if self
            .em_andamento
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            return Err(ErroTeclado::Ocupado);
        }
        let _guarda = GuardaOcupado(&self.em_andamento);

        #[cfg(target_os = "linux")]
        {
            match detectar_sessao_grafica().sessao {
                SessaoGrafica::Wayland => self.obter_portal()?.enviar(atalho),
                SessaoGrafica::X11 => match enigo_backend::enviar_com_enigo(atalho) {
                    Ok(()) => {
                        publicar_falha(&self.falha_tx, None);
                        Ok(())
                    }
                    Err((erro, motivo)) => {
                        publicar_falha(&self.falha_tx, Some(motivo));
                        Err(erro)
                    }
                },
                SessaoGrafica::Nenhuma => {
                    registrar_falha_injetor(
                        MotivoFalhaTeclado::SemSessaoGrafica,
                        Some(MSG_SEM_SESSAO_GRAFICA),
                        None,
                    );
                    publicar_falha(&self.falha_tx, Some(MotivoFalhaTeclado::SemSessaoGrafica));
                    Err(ErroTeclado::Indisponivel)
                }
            }
        }
        #[cfg(target_os = "windows")]
        {
            match enigo_backend::enviar_com_enigo(atalho) {
                Ok(()) => {
                    publicar_falha(&self.falha_tx, None);
                    Ok(())
                }
                Err((erro, motivo)) => {
                    publicar_falha(&self.falha_tx, Some(motivo));
                    Err(erro)
                }
            }
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            let _ = atalho;
            Err(ErroTeclado::Indisponivel)
        }
    }
}

/// Injetor falso para testes determinísticos que registra todas as combinações recebidas.
#[derive(Debug, Default)]
pub struct InjetorFalso {
    estado: StdMutex<EstadoInjetorFalso>,
}

#[derive(Debug, Default)]
struct EstadoInjetorFalso {
    chamadas: Vec<Atalho>,
    erro_configurado: Option<ErroTeclado>,
}

impl InjetorFalso {
    pub fn novo() -> Self {
        Self::default()
    }

    pub fn definir_falha(&self, erro: Option<ErroTeclado>) {
        self.estado
            .lock()
            .expect("mutex do injetor falso não envenenado")
            .erro_configurado = erro;
    }

    pub fn chamadas(&self) -> Vec<Atalho> {
        self.estado
            .lock()
            .expect("mutex do injetor falso não envenenado")
            .chamadas
            .clone()
    }
}

impl InjetorTeclas for InjetorFalso {
    fn enviar(&self, atalho: &Atalho) -> Result<(), ErroTeclado> {
        let mut estado = self
            .estado
            .lock()
            .expect("mutex do injetor falso não envenenado");
        estado.chamadas.push(atalho.clone());
        match estado.erro_configurado {
            Some(erro) => Err(erro),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;

    use tempfile::TempDir;

    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum EventoDispositivo {
        Pressionar(TeclaFisica),
        Soltar(TeclaFisica),
    }

    struct DispositivoFalso {
        eventos: Vec<EventoDispositivo>,
        falhar_no_passo: Option<usize>,
        passo_atual: usize,
    }

    impl DispositivoFalso {
        fn novo(falhar_no_passo: Option<usize>) -> Self {
            Self {
                eventos: Vec::new(),
                falhar_no_passo,
                passo_atual: 0,
            }
        }

        fn registrar(&mut self, evento: EventoDispositivo) -> Result<(), ErroTeclado> {
            let indice = self.passo_atual;
            self.passo_atual += 1;
            if self.falhar_no_passo == Some(indice) {
                return Err(ErroTeclado::FalhaEnvio);
            }
            self.eventos.push(evento);
            Ok(())
        }
    }

    impl DispositivoTeclado for DispositivoFalso {
        fn pressionar(&mut self, tecla: TeclaFisica) -> Result<(), ErroTeclado> {
            self.registrar(EventoDispositivo::Pressionar(tecla))
        }

        fn soltar(&mut self, tecla: TeclaFisica) -> Result<(), ErroTeclado> {
            self.registrar(EventoDispositivo::Soltar(tecla))
        }
    }

    #[test]
    fn sequencia_pressiona_em_ordem_canonica_e_solta_em_ordem_inversa() {
        let mut dev = DispositivoFalso::novo(None);
        let atalho = Atalho {
            modificadores: vec![
                ModificadorTecla::Super,
                ModificadorTecla::Shift,
                ModificadorTecla::Ctrl,
            ],
            tecla: TeclaAtalho::M,
        };

        executar_sequencia_sincrona(&mut dev, &atalho).unwrap();

        let ctrl = TeclaFisica::Modificador(ModificadorTecla::Ctrl);
        let shift = TeclaFisica::Modificador(ModificadorTecla::Shift);
        let super_k = TeclaFisica::Modificador(ModificadorTecla::Super);
        let m = TeclaFisica::Tecla(TeclaAtalho::M);

        assert_eq!(
            dev.eventos,
            vec![
                EventoDispositivo::Pressionar(ctrl),
                EventoDispositivo::Pressionar(shift),
                EventoDispositivo::Pressionar(super_k),
                EventoDispositivo::Pressionar(m),
                EventoDispositivo::Soltar(m),
                EventoDispositivo::Soltar(super_k),
                EventoDispositivo::Soltar(shift),
                EventoDispositivo::Soltar(ctrl),
            ]
        );
    }

    #[test]
    fn falha_no_meio_da_sequencia_solta_todas_as_teclas_ja_pressionadas() {
        let ctrl = TeclaFisica::Modificador(ModificadorTecla::Ctrl);
        let shift = TeclaFisica::Modificador(ModificadorTecla::Shift);
        let m = TeclaFisica::Tecla(TeclaAtalho::M);
        let atalho = Atalho::de_partes(
            &[ModificadorTecla::Ctrl, ModificadorTecla::Shift],
            TeclaAtalho::M,
        );

        // Falha ao pressionar o 2º modificador (passo 1): solta Ctrl.
        let mut dev1 = DispositivoFalso::novo(Some(1));
        assert_eq!(
            executar_sequencia_sincrona(&mut dev1, &atalho),
            Err(ErroTeclado::FalhaEnvio)
        );
        assert_eq!(
            dev1.eventos,
            vec![
                EventoDispositivo::Pressionar(ctrl),
                EventoDispositivo::Soltar(ctrl),
            ]
        );

        // Falha ao pressionar a tecla principal (passo 2): solta Shift, depois Ctrl.
        let mut dev2 = DispositivoFalso::novo(Some(2));
        assert_eq!(
            executar_sequencia_sincrona(&mut dev2, &atalho),
            Err(ErroTeclado::FalhaEnvio)
        );
        assert_eq!(
            dev2.eventos,
            vec![
                EventoDispositivo::Pressionar(ctrl),
                EventoDispositivo::Pressionar(shift),
                EventoDispositivo::Soltar(shift),
                EventoDispositivo::Soltar(ctrl),
            ]
        );

        // Falha ao soltar a tecla principal (passo 3): mesmo assim solta Shift e Ctrl.
        let mut dev3 = DispositivoFalso::novo(Some(3));
        assert_eq!(
            executar_sequencia_sincrona(&mut dev3, &atalho),
            Err(ErroTeclado::FalhaEnvio)
        );
        assert_eq!(
            dev3.eventos,
            vec![
                EventoDispositivo::Pressionar(ctrl),
                EventoDispositivo::Pressionar(shift),
                EventoDispositivo::Pressionar(m),
                EventoDispositivo::Soltar(shift),
                EventoDispositivo::Soltar(ctrl),
            ]
        );
    }

    fn novo_canal_falhas() -> Arc<watch::Sender<EstadoFalhaTeclado>> {
        Arc::new(watch::Sender::new(EstadoFalhaTeclado::default()))
    }

    fn sondagem_valida(uid: u32) -> SondagemRuntimeDir {
        SondagemRuntimeDir {
            uid_processo: uid,
            uid_diretorio: uid,
            modo_diretorio: 0o700,
            eh_diretorio_real: true,
            candidatos: vec![CandidatoSocketWayland {
                tipo: TipoEntradaSocket::SocketUnix,
                uid,
            }],
        }
    }

    #[test]
    fn deteccao_sessao_cobre_os_sete_casos_da_especificacao() {
        let uid = 1000;
        let valida = sondagem_valida(uid);

        // 1) env Wayland (por WAYLAND_DISPLAY ou XDG_SESSION_TYPE, independente de GDK_BACKEND e DISPLAY).
        assert_eq!(
            decidir_sessao_linux(
                AmbienteSessao {
                    xdg_session_type: Some("wayland"),
                    wayland_display: None,
                    display: None,
                    _gdk_backend: None,
                },
                None,
            ),
            DeteccaoSessao {
                sessao: SessaoGrafica::Wayland,
                origem: OrigemDeteccaoSessao::Env,
            }
        );
        assert_eq!(
            decidir_sessao_linux(
                AmbienteSessao {
                    xdg_session_type: Some("Wayland"),
                    wayland_display: None,
                    display: Some(":0"),
                    _gdk_backend: Some("x11"),
                },
                None,
            ),
            DeteccaoSessao {
                sessao: SessaoGrafica::Wayland,
                origem: OrigemDeteccaoSessao::Env,
            }
        );
        assert_eq!(
            decidir_sessao_linux(
                AmbienteSessao {
                    xdg_session_type: Some("x11"),
                    wayland_display: Some("wayland-0"),
                    display: Some(":0"),
                    _gdk_backend: Some("x11"),
                },
                None,
            ),
            DeteccaoSessao {
                sessao: SessaoGrafica::Wayland,
                origem: OrigemDeteccaoSessao::Env,
            }
        );

        // 2) env X11 (mesmo com socket Wayland válido presente, DISPLAY tem prioridade).
        assert_eq!(
            decidir_sessao_linux(
                AmbienteSessao {
                    xdg_session_type: Some("x11"),
                    wayland_display: Some("  "),
                    display: Some(":0"),
                    _gdk_backend: Some("wayland"),
                },
                Some(&valida),
            ),
            DeteccaoSessao {
                sessao: SessaoGrafica::X11,
                origem: OrigemDeteccaoSessao::Env,
            }
        );

        // 3) sem env com socket válido.
        let sem_env = AmbienteSessao::default();
        assert_eq!(
            decidir_sessao_linux(sem_env, Some(&valida)),
            DeteccaoSessao {
                sessao: SessaoGrafica::Wayland,
                origem: OrigemDeteccaoSessao::SocketRuntimeDir,
            }
        );

        // 4) sem env com arquivo comum (ou link simbólico).
        let arquivo_comum = SondagemRuntimeDir {
            candidatos: vec![CandidatoSocketWayland {
                tipo: TipoEntradaSocket::ArquivoComum,
                uid,
            }],
            ..valida.clone()
        };
        assert_eq!(
            decidir_sessao_linux(sem_env, Some(&arquivo_comum)),
            DeteccaoSessao {
                sessao: SessaoGrafica::Nenhuma,
                origem: OrigemDeteccaoSessao::Nenhum,
            }
        );
        let link = SondagemRuntimeDir {
            candidatos: vec![CandidatoSocketWayland {
                tipo: TipoEntradaSocket::LinkSimbolico,
                uid,
            }],
            ..valida.clone()
        };
        assert_eq!(
            decidir_sessao_linux(sem_env, Some(&link)),
            DeteccaoSessao {
                sessao: SessaoGrafica::Nenhuma,
                origem: OrigemDeteccaoSessao::Nenhum,
            }
        );

        // 5) socket de outro dono (ou diretório de outro dono).
        let outro_dono_socket = SondagemRuntimeDir {
            candidatos: vec![CandidatoSocketWayland {
                tipo: TipoEntradaSocket::SocketUnix,
                uid: uid + 1,
            }],
            ..valida.clone()
        };
        assert_eq!(
            decidir_sessao_linux(sem_env, Some(&outro_dono_socket)),
            DeteccaoSessao {
                sessao: SessaoGrafica::Nenhuma,
                origem: OrigemDeteccaoSessao::Nenhum,
            }
        );
        let outro_dono_dir = SondagemRuntimeDir {
            uid_diretorio: uid + 1,
            ..valida.clone()
        };
        assert_eq!(
            decidir_sessao_linux(sem_env, Some(&outro_dono_dir)),
            DeteccaoSessao {
                sessao: SessaoGrafica::Nenhuma,
                origem: OrigemDeteccaoSessao::Nenhum,
            }
        );

        // 6) diretório com modo errado (ou não sendo diretório real).
        for modo in [0o755, 0o777, 0o705, 0o750] {
            let modo_errado = SondagemRuntimeDir {
                modo_diretorio: modo,
                ..valida.clone()
            };
            assert_eq!(
                decidir_sessao_linux(sem_env, Some(&modo_errado)),
                DeteccaoSessao {
                    sessao: SessaoGrafica::Nenhuma,
                    origem: OrigemDeteccaoSessao::Nenhum,
                }
            );
        }
        let dir_symlink = SondagemRuntimeDir {
            eh_diretorio_real: false,
            ..valida.clone()
        };
        assert_eq!(
            decidir_sessao_linux(sem_env, Some(&dir_symlink)),
            DeteccaoSessao {
                sessao: SessaoGrafica::Nenhuma,
                origem: OrigemDeteccaoSessao::Nenhum,
            }
        );

        // 7) nada encontrado (sondagem ausente ou lista vazia).
        assert_eq!(
            decidir_sessao_linux(sem_env, None),
            DeteccaoSessao {
                sessao: SessaoGrafica::Nenhuma,
                origem: OrigemDeteccaoSessao::Nenhum,
            }
        );
        let vazio = SondagemRuntimeDir {
            candidatos: Vec::new(),
            ..valida
        };
        assert_eq!(
            decidir_sessao_linux(sem_env, Some(&vazio)),
            DeteccaoSessao {
                sessao: SessaoGrafica::Nenhuma,
                origem: OrigemDeteccaoSessao::Nenhum,
            }
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn sondagem_runtime_dir_e_socket_dbus_validam_tipo_modo_e_symlink() {
        use std::os::unix::fs::PermissionsExt;
        use std::os::unix::net::UnixListener;

        let dir_valido = TempDir::new().unwrap();
        std::fs::set_permissions(dir_valido.path(), std::fs::Permissions::from_mode(0o700))
            .unwrap();

        // Socket real em wayland-2 e socket real em bus.
        let sock_path = dir_valido.path().join("wayland-2");
        let _listener_wl = UnixListener::bind(&sock_path).unwrap();
        let bus_path = dir_valido.path().join("bus");
        let _listener_bus = UnixListener::bind(&bus_path).unwrap();

        let sondagem = sondar_runtime_dir_em(dir_valido.path()).unwrap();
        assert_eq!(
            decidir_sessao_linux(AmbienteSessao::default(), Some(&sondagem)),
            DeteccaoSessao {
                sessao: SessaoGrafica::Wayland,
                origem: OrigemDeteccaoSessao::SocketRuntimeDir,
            }
        );
        assert_eq!(validar_socket_dbus_em(dir_valido.path()), Some(bus_path));

        // Arquivo comum em wayland-0 e bus é rejeitado.
        let dir_comum = TempDir::new().unwrap();
        std::fs::set_permissions(dir_comum.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::write(dir_comum.path().join("wayland-0"), "nao-socket").unwrap();
        std::fs::write(dir_comum.path().join("bus"), "nao-socket").unwrap();

        let sondagem_comum = sondar_runtime_dir_em(dir_comum.path()).unwrap();
        assert_eq!(
            decidir_sessao_linux(AmbienteSessao::default(), Some(&sondagem_comum)),
            DeteccaoSessao {
                sessao: SessaoGrafica::Nenhuma,
                origem: OrigemDeteccaoSessao::Nenhum,
            }
        );
        assert_eq!(validar_socket_dbus_em(dir_comum.path()), None);

        // Symlink apontando para socket real também é rejeitado.
        let dir_link = TempDir::new().unwrap();
        std::fs::set_permissions(dir_link.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        std::os::unix::fs::symlink(&sock_path, dir_link.path().join("wayland-0")).unwrap();
        std::os::unix::fs::symlink(dir_valido.path().join("bus"), dir_link.path().join("bus"))
            .unwrap();

        let sondagem_link = sondar_runtime_dir_em(dir_link.path()).unwrap();
        assert_eq!(
            decidir_sessao_linux(AmbienteSessao::default(), Some(&sondagem_link)),
            DeteccaoSessao {
                sessao: SessaoGrafica::Nenhuma,
                origem: OrigemDeteccaoSessao::Nenhum,
            }
        );
        assert_eq!(validar_socket_dbus_em(dir_link.path()), None);

        // Diretório com modo 0755 é rejeitado.
        std::fs::set_permissions(dir_valido.path(), std::fs::Permissions::from_mode(0o755))
            .unwrap();
        let sondagem_modo = sondar_runtime_dir_em(dir_valido.path()).unwrap();
        assert_eq!(
            decidir_sessao_linux(AmbienteSessao::default(), Some(&sondagem_modo)),
            DeteccaoSessao {
                sessao: SessaoGrafica::Nenhuma,
                origem: OrigemDeteccaoSessao::Nenhum,
            }
        );
        assert_eq!(validar_socket_dbus_em(dir_valido.path()), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn uid_processo_indisponivel_ou_diferente_falha_fechado() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        use std::os::unix::net::UnixListener;

        let dir = TempDir::new().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let _listener_wl = UnixListener::bind(dir.path().join("wayland-0")).unwrap();
        let _listener_bus = UnixListener::bind(dir.path().join("bus")).unwrap();

        let uid_real = std::fs::metadata(dir.path()).unwrap().uid();

        // /proc/self inacessível retorna None (sem fallback para o dono do diretório).
        assert_eq!(uid_processo_em(&dir.path().join("proc-inexistente")), None);

        // Sem UID do processo, sondagem e fallback D-Bus falham fechados.
        let sondagem_sem_uid = sondar_runtime_dir_em_com_uid(dir.path(), None);
        assert_eq!(sondagem_sem_uid, None);
        assert_eq!(
            decidir_sessao_linux(AmbienteSessao::default(), sondagem_sem_uid.as_ref()),
            DeteccaoSessao {
                sessao: SessaoGrafica::Nenhuma,
                origem: OrigemDeteccaoSessao::Nenhum,
            }
        );
        assert_eq!(validar_socket_dbus_em_com_uid(dir.path(), None), None);

        // UID de outro usuário também falha fechado mesmo com sockets válidos.
        let outro_uid = Some(uid_real.wrapping_add(1));
        let sondagem_outro_uid = sondar_runtime_dir_em_com_uid(dir.path(), outro_uid);
        assert_eq!(
            decidir_sessao_linux(AmbienteSessao::default(), sondagem_outro_uid.as_ref()),
            DeteccaoSessao {
                sessao: SessaoGrafica::Nenhuma,
                origem: OrigemDeteccaoSessao::Nenhum,
            }
        );
        assert_eq!(validar_socket_dbus_em_com_uid(dir.path(), outro_uid), None);
    }

    #[cfg(unix)]
    #[test]
    fn token_portal_gravado_com_0600_pasta_0700_e_nunca_aparece_em_debug_ou_erro() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TempDir::new().unwrap();
        let pasta = dir.path().join("cfg");
        let caminho = pasta.join(NOME_ARQUIVO_TOKEN_PORTAL);
        let store = ArmazenamentoTokenPortal::new(caminho.clone());

        let segredo = "token-portal-ultra-secreto-987654";
        let token = TokenRestauracao::novo(segredo).unwrap();
        store.salvar(&token).unwrap();

        let modo_pasta = std::fs::metadata(&pasta).unwrap().permissions().mode() & 0o777;
        assert_eq!(modo_pasta, 0o700);
        let modo_arquivo = std::fs::metadata(&caminho).unwrap().permissions().mode() & 0o777;
        assert_eq!(modo_arquivo, 0o600);

        let dbg_token = format!("{token:?}");
        let dbg_store = format!("{store:?}");
        let dbg_erro = format!(
            "{:?} {}",
            ErroTeclado::Indisponivel,
            ErroTeclado::FalhaEnvio
        );
        assert!(!dbg_token.contains(segredo));
        assert!(!dbg_store.contains(segredo));
        assert!(!dbg_erro.contains(segredo));

        assert_eq!(store.ler(), Some(token));
        store.apagar();
        assert!(store.ler().is_none());
    }

    #[derive(Clone)]
    struct SessaoFalsa {
        id: usize,
        encerrada: Arc<AtomicBool>,
    }

    type RespostaAberturaFalsa = Result<Option<String>, ErroDetalhadoAbertura>;

    fn erro_abertura_falso(
        tipo: ErroAberturaPortal,
        motivo: MotivoFalhaTeclado,
        detalhe: Option<&str>,
    ) -> ErroDetalhadoAbertura {
        ErroDetalhadoAbertura {
            tipo,
            motivo,
            detalhe: detalhe.map(ToOwned::to_owned),
        }
    }

    struct ClientePortalFalso {
        aberturas: Arc<StdMutex<Vec<Option<String>>>>,
        fila_abertura: Arc<StdMutex<VecDeque<RespostaAberturaFalsa>>>,
        eventos: Arc<StdMutex<Vec<(usize, i32, bool)>>>,
        falhar_keysym_no_indice: Arc<StdMutex<Option<usize>>>,
        chamadas_keysym: Arc<AtomicUsize>,
        atraso_abertura: Option<Duration>,
        atraso_envio: Option<Duration>,
        atraso_keysym_no_indice: Option<(usize, Duration)>,
        proximo_id: Arc<AtomicUsize>,
    }

    impl ClientePortalFalso {
        fn novo(fila: Vec<RespostaAberturaFalsa>) -> Self {
            Self {
                aberturas: Arc::new(StdMutex::new(Vec::new())),
                fila_abertura: Arc::new(StdMutex::new(fila.into())),
                eventos: Arc::new(StdMutex::new(Vec::new())),
                falhar_keysym_no_indice: Arc::new(StdMutex::new(None)),
                chamadas_keysym: Arc::new(AtomicUsize::new(0)),
                atraso_abertura: None,
                atraso_envio: None,
                atraso_keysym_no_indice: None,
                proximo_id: Arc::new(AtomicUsize::new(1)),
            }
        }
    }

    impl ClientePortal for ClientePortalFalso {
        type Sessao = SessaoFalsa;

        async fn abrir_sessao(
            &mut self,
            token: Option<&str>,
        ) -> Result<SessaoAberta<Self::Sessao>, ErroDetalhadoAbertura> {
            if let Some(atraso) = self.atraso_abertura {
                tokio::time::sleep(atraso).await;
            }
            self.aberturas
                .lock()
                .unwrap()
                .push(token.map(ToOwned::to_owned));
            let proximo = self
                .fila_abertura
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or(Ok(None));
            match proximo {
                Ok(novo_token) => {
                    let id = self.proximo_id.fetch_add(1, Ordering::Relaxed);
                    Ok(SessaoAberta {
                        sessao: SessaoFalsa {
                            id,
                            encerrada: Arc::new(AtomicBool::new(false)),
                        },
                        novo_token: novo_token.and_then(TokenRestauracao::novo),
                    })
                }
                Err(erro) => Err(erro),
            }
        }

        fn sessao_encerrada(sessao: &Self::Sessao) -> bool {
            sessao.encerrada.load(Ordering::Acquire)
        }

        async fn enviar_keysym(
            &self,
            sessao: &Self::Sessao,
            keysym: i32,
            pressionada: bool,
        ) -> Result<(), ErroTeclado> {
            let idx = self.chamadas_keysym.fetch_add(1, Ordering::Relaxed);
            if let Some((alvo, atraso)) = self.atraso_keysym_no_indice
                && alvo == idx
            {
                tokio::time::sleep(atraso).await;
            } else if let Some(atraso) = self.atraso_envio {
                tokio::time::sleep(atraso).await;
            }
            if *self.falhar_keysym_no_indice.lock().unwrap() == Some(idx) {
                return Err(ErroTeclado::FalhaEnvio);
            }
            self.eventos
                .lock()
                .unwrap()
                .push((sessao.id, keysym, pressionada));
            Ok(())
        }

        async fn fechar_sessao(&self, _sessao: Self::Sessao) {}
    }

    #[tokio::test]
    async fn portal_abre_sob_demanda_serializa_concorrencia_e_reutiliza_sessao() {
        let dir = TempDir::new().unwrap();
        let store = ArmazenamentoTokenPortal::new(dir.path().join(NOME_ARQUIVO_TOKEN_PORTAL));
        let mut cliente = ClientePortalFalso::novo(vec![Ok(Some("tok-1".to_owned()))]);
        cliente.atraso_abertura = Some(Duration::from_millis(25));
        let aberturas = Arc::clone(&cliente.aberturas);

        let injetor = Arc::new(InjetorPortal::novo(cliente, store, novo_canal_falhas()).unwrap());
        assert!(aberturas.lock().unwrap().is_empty());

        let atalho = Atalho::de_partes(&[ModificadorTecla::Ctrl], TeclaAtalho::T);
        let inj1 = Arc::clone(&injetor);
        let inj2 = Arc::clone(&injetor);
        let a1 = atalho.clone();
        let a2 = atalho.clone();
        let (r1, r2) = tokio::join!(
            tokio::task::spawn_blocking(move || inj1.enviar(&a1)),
            tokio::task::spawn_blocking(move || inj2.enviar(&a2)),
        );
        assert_eq!(r1.unwrap(), Ok(()));
        assert_eq!(r2.unwrap(), Ok(()));
        assert_eq!(aberturas.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn portal_apaga_token_recusado_pede_novo_e_reabre_quando_sessao_cai() {
        let dir = TempDir::new().unwrap();
        let caminho = dir.path().join(NOME_ARQUIVO_TOKEN_PORTAL);
        let store = ArmazenamentoTokenPortal::new(caminho.clone());
        store
            .salvar(&TokenRestauracao::novo("tok-antigo").unwrap())
            .unwrap();

        let cliente = ClientePortalFalso::novo(vec![
            Err(erro_abertura_falso(
                ErroAberturaPortal::TokenRecusadoOuFalha,
                MotivoFalhaTeclado::PortalRespostaErro,
                Some("token recusado"),
            )),
            Ok(Some("tok-novo".to_owned())),
            Ok(Some("tok-novo-2".to_owned())),
        ]);
        let aberturas = Arc::clone(&cliente.aberturas);
        let falhar_no = Arc::clone(&cliente.falhar_keysym_no_indice);
        let injetor = InjetorPortal::novo(cliente, store, novo_canal_falhas()).unwrap();

        let atalho = Atalho::de_partes(&[ModificadorTecla::Ctrl], TeclaAtalho::M);
        injetor.enviar(&atalho).unwrap();

        assert_eq!(
            *aberturas.lock().unwrap(),
            vec![Some("tok-antigo".to_owned()), None]
        );
        assert_eq!(std::fs::read_to_string(&caminho).unwrap(), "tok-novo");

        // Simula queda da sessão na 1ª tecla da chamada seguinte: reabre uma única vez.
        *falhar_no.lock().unwrap() = Some(4);
        injetor.enviar(&atalho).unwrap();
        assert_eq!(aberturas.lock().unwrap().len(), 3);
        assert_eq!(std::fs::read_to_string(&caminho).unwrap(), "tok-novo-2");
    }

    #[tokio::test]
    async fn portal_negado_ou_ausente_retorna_indisponivel_e_falha_no_meio_solta_teclas() {
        let dir = TempDir::new().unwrap();
        let store_neg = ArmazenamentoTokenPortal::new(dir.path().join("neg.token"));
        let injetor_neg = InjetorPortal::novo(
            ClientePortalFalso::novo(vec![Err(erro_abertura_falso(
                ErroAberturaPortal::NegadoPeloUsuario,
                MotivoFalhaTeclado::PortalNegado,
                Some("cancelado pelo usuário"),
            ))]),
            store_neg,
            novo_canal_falhas(),
        )
        .unwrap();
        let atalho = Atalho::de_partes(
            &[ModificadorTecla::Ctrl, ModificadorTecla::Shift],
            TeclaAtalho::M,
        );
        assert_eq!(injetor_neg.enviar(&atalho), Err(ErroTeclado::Indisponivel));

        let store_aus = ArmazenamentoTokenPortal::new(dir.path().join("aus.token"));
        let injetor_aus = InjetorPortal::novo(
            ClientePortalFalso::novo(vec![Err(erro_abertura_falso(
                ErroAberturaPortal::PortalAusente,
                MotivoFalhaTeclado::PortalAusente,
                Some("serviço ausente"),
            ))]),
            store_aus,
            novo_canal_falhas(),
        )
        .unwrap();
        assert_eq!(injetor_aus.enviar(&atalho), Err(ErroTeclado::Indisponivel));

        // Falha ao pressionar a tecla principal (índice 2): solta Shift e Ctrl.
        let store_meio = ArmazenamentoTokenPortal::new(dir.path().join("meio.token"));
        let cliente_meio = ClientePortalFalso::novo(vec![Ok(None)]);
        *cliente_meio.falhar_keysym_no_indice.lock().unwrap() = Some(2);
        let eventos = Arc::clone(&cliente_meio.eventos);
        let injetor_meio =
            InjetorPortal::novo(cliente_meio, store_meio, novo_canal_falhas()).unwrap();

        assert_eq!(injetor_meio.enviar(&atalho), Err(ErroTeclado::FalhaEnvio));
        let ctrl_ks = keysym_de_tecla_fisica(TeclaFisica::Modificador(ModificadorTecla::Ctrl));
        let shift_ks = keysym_de_tecla_fisica(TeclaFisica::Modificador(ModificadorTecla::Shift));
        assert_eq!(
            *eventos.lock().unwrap(),
            vec![
                (1, ctrl_ks, true),
                (1, shift_ks, true),
                (1, shift_ks, false),
                (1, ctrl_ks, false),
            ]
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn injetor_portal_funciona_em_runtime_tokio_multi_thread_e_spawn_blocking_sem_panico() {
        let dir = TempDir::new().unwrap();
        let store = ArmazenamentoTokenPortal::new(dir.path().join(NOME_ARQUIVO_TOKEN_PORTAL));
        let cliente = ClientePortalFalso::novo(vec![Ok(Some("tok-mt".to_owned()))]);
        let aberturas = Arc::clone(&cliente.aberturas);
        let injetor = Arc::new(InjetorPortal::novo(cliente, store, novo_canal_falhas()).unwrap());
        let atalho = Atalho::de_partes(
            &[ModificadorTecla::Ctrl, ModificadorTecla::Alt],
            TeclaAtalho::T,
        );

        // Chamada direta dentro de worker Tokio multi-thread (antes panicava com Handle::block_on).
        assert_eq!(injetor.enviar(&atalho), Ok(()));

        // Chamada via spawn_blocking reutilizando a mesma sessão.
        let injetor_sb = Arc::clone(&injetor);
        let atalho_sb = atalho.clone();
        let res = tokio::task::spawn_blocking(move || injetor_sb.enviar(&atalho_sb))
            .await
            .unwrap();
        assert_eq!(res, Ok(()));
        assert_eq!(aberturas.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn portal_respeita_tempo_limite_na_abertura_e_no_envio() {
        let prazos = PrazosPortal {
            abertura: Duration::from_millis(60),
            envio: Duration::from_millis(60),
            soltura: Duration::from_millis(60),
        };
        let atalho = Atalho::de_partes(&[ModificadorTecla::Ctrl], TeclaAtalho::T);
        let atalho_combo = Atalho::de_partes(
            &[ModificadorTecla::Ctrl, ModificadorTecla::Alt],
            TeclaAtalho::T,
        );

        // Abertura lenta estoura o limite e devolve Indisponivel rapidamente.
        let dir1 = TempDir::new().unwrap();
        let store1 = ArmazenamentoTokenPortal::new(dir1.path().join("abertura.token"));
        let mut cliente1 = ClientePortalFalso::novo(vec![Ok(None)]);
        cliente1.atraso_abertura = Some(Duration::from_millis(500));
        let injetor1 =
            InjetorPortal::novo_com_prazos(cliente1, store1, prazos, novo_canal_falhas()).unwrap();

        let inicio1 = std::time::Instant::now();
        assert_eq!(injetor1.enviar(&atalho), Err(ErroTeclado::Indisponivel));
        assert!(inicio1.elapsed() < Duration::from_millis(400));

        // Timeout no meio da sequência: trava ao pressionar T (índice 2) após Ctrl e Alt.
        // Deve devolver FalhaEnvio rapidamente e soltar T, Alt e Ctrl em ordem inversa.
        let dir2 = TempDir::new().unwrap();
        let store2 = ArmazenamentoTokenPortal::new(dir2.path().join("envio-meio.token"));
        let mut cliente2 = ClientePortalFalso::novo(vec![Ok(None)]);
        cliente2.atraso_keysym_no_indice = Some((2, Duration::from_millis(500)));
        let eventos2 = Arc::clone(&cliente2.eventos);
        let injetor2 =
            InjetorPortal::novo_com_prazos(cliente2, store2, prazos, novo_canal_falhas()).unwrap();

        let inicio2 = std::time::Instant::now();
        assert_eq!(injetor2.enviar(&atalho_combo), Err(ErroTeclado::FalhaEnvio));
        assert!(inicio2.elapsed() < Duration::from_millis(400));

        let ctrl_ks = keysym_de_tecla_fisica(TeclaFisica::Modificador(ModificadorTecla::Ctrl));
        let alt_ks = keysym_de_tecla_fisica(TeclaFisica::Modificador(ModificadorTecla::Alt));
        let t_ks = keysym_de_tecla_fisica(TeclaFisica::Tecla(TeclaAtalho::T));
        assert_eq!(
            *eventos2.lock().unwrap(),
            vec![
                (1, ctrl_ks, true),
                (1, alt_ks, true),
                (1, t_ks, false),
                (1, alt_ks, false),
                (1, ctrl_ks, false),
            ]
        );

        // Todas as chamadas de envio lentas (inclusive soltura): estoura prazos sem travar.
        let dir3 = TempDir::new().unwrap();
        let store3 = ArmazenamentoTokenPortal::new(dir3.path().join("envio-lento.token"));
        let mut cliente3 = ClientePortalFalso::novo(vec![Ok(None)]);
        cliente3.atraso_envio = Some(Duration::from_millis(500));
        let injetor3 =
            InjetorPortal::novo_com_prazos(cliente3, store3, prazos, novo_canal_falhas()).unwrap();

        let inicio3 = std::time::Instant::now();
        assert_eq!(injetor3.enviar(&atalho), Err(ErroTeclado::FalhaEnvio));
        assert!(inicio3.elapsed() < Duration::from_millis(400));
    }

    #[test]
    fn log_de_falha_registra_motivo_sem_token_nem_combinacao() {
        #[derive(Clone, Default)]
        struct EscritorBuffer(Arc<StdMutex<Vec<u8>>>);

        impl std::io::Write for EscritorBuffer {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(buf);
                Ok(buf.len())
            }

            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        let buffer = Arc::new(StdMutex::new(Vec::<u8>::new()));
        let escritor = EscritorBuffer(Arc::clone(&buffer));
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_max_level(tracing::Level::WARN)
            .with_writer(move || escritor.clone())
            .finish();

        let dir = TempDir::new().unwrap();
        let store = ArmazenamentoTokenPortal::new(dir.path().join(NOME_ARQUIVO_TOKEN_PORTAL));
        let token_secreto = "segredo-super-confidencial-12345";
        store
            .salvar(&TokenRestauracao::novo(token_secreto).unwrap())
            .unwrap();

        let detalhe_com_token = format!("falha D-Bus com {token_secreto}");
        let cliente = ClientePortalFalso::novo(vec![
            Err(erro_abertura_falso(
                ErroAberturaPortal::TokenRecusadoOuFalha,
                MotivoFalhaTeclado::ZbusErro,
                Some(&detalhe_com_token),
            )),
            Err(erro_abertura_falso(
                ErroAberturaPortal::NegadoPeloUsuario,
                MotivoFalhaTeclado::PortalNegado,
                Some("diálogo cancelado"),
            )),
        ]);
        let injetor = InjetorPortal::novo(cliente, store, novo_canal_falhas()).unwrap();
        let atalho = Atalho::de_partes(
            &[ModificadorTecla::Ctrl, ModificadorTecla::Alt],
            TeclaAtalho::T,
        );

        tracing::subscriber::with_default(subscriber, || {
            assert_eq!(injetor.enviar(&atalho), Err(ErroTeclado::Indisponivel));
        });

        let saida = String::from_utf8(buffer.lock().unwrap().clone()).unwrap();
        assert!(saida.contains("zbus_erro"), "log obtido: {saida}");
        assert!(saida.contains("portal_negado"), "log obtido: {saida}");
        assert!(saida.contains("falha D-Bus"), "log obtido: {saida}");
        assert!(
            !saida.contains(token_secreto),
            "token vazou no log: {saida}"
        );
        assert!(!saida.contains("Ctrl"), "combinação vazou no log: {saida}");
        assert!(!saida.contains("Alt"), "combinação vazou no log: {saida}");
        assert!(!saida.contains("ctrl"), "combinação vazou no log: {saida}");
        assert!(!saida.contains("alt"), "combinação vazou no log: {saida}");
        assert!(
            !saida.contains("TeclaAtalho"),
            "combinação vazou no log: {saida}"
        );
    }

    #[tokio::test]
    async fn timeout_no_meio_do_pressionar_tambem_solta_a_tecla_em_andamento() {
        let prazos = PrazosPortal {
            abertura: Duration::from_millis(60),
            envio: Duration::from_millis(60),
            soltura: Duration::from_millis(60),
        };
        let atalho = Atalho::de_partes(&[ModificadorTecla::Ctrl], TeclaAtalho::T);
        let ctrl_ks = keysym_de_tecla_fisica(TeclaFisica::Modificador(ModificadorTecla::Ctrl));
        let t_ks = keysym_de_tecla_fisica(TeclaFisica::Tecla(TeclaAtalho::T));

        // Trava durante enviar_keysym(Ctrl, true) (índice 0): deve soltar Ctrl mesmo sem o await concluir.
        let dir1 = TempDir::new().unwrap();
        let store1 = ArmazenamentoTokenPortal::new(dir1.path().join("t0.token"));
        let mut cliente1 = ClientePortalFalso::novo(vec![Ok(None)]);
        cliente1.atraso_keysym_no_indice = Some((0, Duration::from_millis(500)));
        let eventos1 = Arc::clone(&cliente1.eventos);
        let injetor1 =
            InjetorPortal::novo_com_prazos(cliente1, store1, prazos, novo_canal_falhas()).unwrap();
        assert_eq!(injetor1.enviar(&atalho), Err(ErroTeclado::FalhaEnvio));
        assert_eq!(*eventos1.lock().unwrap(), vec![(1, ctrl_ks, false)]);

        // Trava durante enviar_keysym(T, true) (índice 1): deve soltar T e depois Ctrl.
        let dir2 = TempDir::new().unwrap();
        let store2 = ArmazenamentoTokenPortal::new(dir2.path().join("t1.token"));
        let mut cliente2 = ClientePortalFalso::novo(vec![Ok(None)]);
        cliente2.atraso_keysym_no_indice = Some((1, Duration::from_millis(500)));
        let eventos2 = Arc::clone(&cliente2.eventos);
        let injetor2 =
            InjetorPortal::novo_com_prazos(cliente2, store2, prazos, novo_canal_falhas()).unwrap();
        assert_eq!(injetor2.enviar(&atalho), Err(ErroTeclado::FalhaEnvio));
        assert_eq!(
            *eventos2.lock().unwrap(),
            vec![(1, ctrl_ks, true), (1, t_ks, false), (1, ctrl_ks, false)]
        );
    }

    #[tokio::test]
    async fn portal_publica_ultimo_motivo_falha_e_limpa_em_sucesso() {
        let dir = TempDir::new().unwrap();
        let store = ArmazenamentoTokenPortal::new(dir.path().join("motivo.token"));
        let falha_tx = novo_canal_falhas();
        let mut falha_rx = falha_tx.subscribe();
        let cliente = ClientePortalFalso::novo(vec![
            Err(erro_abertura_falso(
                ErroAberturaPortal::NegadoPeloUsuario,
                MotivoFalhaTeclado::PortalNegado,
                Some("cancelado"),
            )),
            Err(erro_abertura_falso(
                ErroAberturaPortal::NegadoPeloUsuario,
                MotivoFalhaTeclado::PortalNegado,
                Some("cancelado de novo"),
            )),
            Ok(None),
        ]);
        let injetor = InjetorPortal::novo(cliente, store, falha_tx).unwrap();
        let atalho = Atalho::de_partes(&[ModificadorTecla::Ctrl], TeclaAtalho::T);

        assert_eq!(injetor.enviar(&atalho), Err(ErroTeclado::Indisponivel));
        falha_rx.changed().await.unwrap();
        let e1 = *falha_rx.borrow_and_update();
        assert_eq!(e1.motivo, Some(MotivoFalhaTeclado::PortalNegado));
        assert_eq!(e1.sequencia, 1);

        // Segunda falha com o mesmo motivo incrementa a sequência para renotificar a UI.
        assert_eq!(injetor.enviar(&atalho), Err(ErroTeclado::Indisponivel));
        falha_rx.changed().await.unwrap();
        let e2 = *falha_rx.borrow_and_update();
        assert_eq!(e2.motivo, Some(MotivoFalhaTeclado::PortalNegado));
        assert_eq!(e2.sequencia, 2);

        // Sucesso limpa o motivo.
        assert_eq!(injetor.enviar(&atalho), Ok(()));
        falha_rx.changed().await.unwrap();
        let e3 = *falha_rx.borrow_and_update();
        assert_eq!(e3.motivo, None);
        assert_eq!(e3.sequencia, 3);
    }

    #[test]
    fn log_sem_sessao_grafica_exibe_mensagem_em_portugues() {
        #[derive(Clone, Default)]
        struct EscritorBuffer(Arc<StdMutex<Vec<u8>>>);

        impl std::io::Write for EscritorBuffer {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(buf);
                Ok(buf.len())
            }

            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        let buffer = Arc::new(StdMutex::new(Vec::<u8>::new()));
        let escritor = EscritorBuffer(Arc::clone(&buffer));
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_max_level(tracing::Level::WARN)
            .with_writer(move || escritor.clone())
            .finish();

        tracing::subscriber::with_default(subscriber, || {
            registrar_falha_injetor(
                MotivoFalhaTeclado::SemSessaoGrafica,
                Some(MSG_SEM_SESSAO_GRAFICA),
                None,
            );
        });

        let saida = String::from_utf8(buffer.lock().unwrap().clone()).unwrap();
        assert!(saida.contains("sem_sessao_grafica"), "log obtido: {saida}");
        assert!(
            saida.contains(MSG_SEM_SESSAO_GRAFICA),
            "log obtido: {saida}"
        );
        assert!(
            !saida.contains("wayland_nao_detectado"),
            "motivo antigo presente no log: {saida}"
        );
    }
}
