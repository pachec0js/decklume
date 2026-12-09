//! Convites de pareamento, confirmação no PC, limite global e revogação de sessões.

use std::fmt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use subtle::ConstantTimeEq;
use thiserror::Error;
use tokio::sync::oneshot;

use crate::aparelhos::{
    ArmazenamentoAparelhos, ChaveAparelho, ErroArmazenamento, ResumoAparelho, agora_unix_segundos,
};
use crate::limitador::LimitadorTaxa;
use crate::sessao::{SessaoAutenticada, verificar_prova_autenticacao};

/// Validade padrão de um convite de pareamento (120 segundos).
pub const VALIDADE_CONVITE: Duration = Duration::from_secs(120);

/// Prazo para o usuário aceitar ou recusar o pareamento na janela do PC (60 segundos).
pub const PRAZO_CONFIRMACAO_PAREAMENTO: Duration = Duration::from_secs(60);

/// Prazo para o cliente autenticar após receber o `ola` (10 segundos).
pub const PRAZO_AUTENTICACAO: Duration = Duration::from_secs(10);

/// Quantidade máxima de tentativas erradas antes de invalidar o convite ativo.
pub const MAX_TENTATIVAS_ERRADAS_CONVITE: u8 = 5;

/// Quantidade máxima de tentativas de pareamento por minuto em todo o servidor.
pub const LIMITE_TENTATIVAS_PAREAMENTO_POR_MINUTO: usize = 10;

/// Tamanho do segredo aleatório do convite (256 bits).
pub const TAMANHO_SEGREDO_PAREAMENTO: usize = 32;

/// Quantidade de caracteres do código digitável de pareamento.
pub const TAMANHO_CODIGO_PAREAMENTO: usize = 12;

const TAMANHO_ID_PEDIDO: usize = 16;

/// Alfabeto Crockford base32 sem `I`, `L`, `O` e `U`.
pub const ALFABETO_CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// Prazos configuráveis de segurança (úteis também para testes determinísticos).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConfigSeguranca {
    pub validade_convite: Duration,
    pub prazo_confirmacao: Duration,
    pub prazo_autenticacao: Duration,
}

impl Default for ConfigSeguranca {
    fn default() -> Self {
        Self {
            validade_convite: VALIDADE_CONVITE,
            prazo_confirmacao: PRAZO_CONFIRMACAO_PAREAMENTO,
            prazo_autenticacao: PRAZO_AUTENTICACAO,
        }
    }
}

/// Convite recém-criado para exibição na janela do PC.
#[derive(Clone)]
pub struct ConviteCriado {
    segredo: String,
    codigo: String,
    validade_segundos: u64,
}

impl ConviteCriado {
    /// Segredo em base64url para o fragmento `#p=<segredo>` do QR code.
    pub fn segredo(&self) -> &str {
        &self.segredo
    }

    /// Código formatado como `XXXX-XXXX-XXXX`.
    pub fn codigo(&self) -> &str {
        &self.codigo
    }

    /// Tempo de validade em segundos.
    pub fn validade_segundos(&self) -> u64 {
        self.validade_segundos
    }
}

impl fmt::Debug for ConviteCriado {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConviteCriado")
            .field("segredo", &"[oculto]")
            .field("codigo", &"[oculto]")
            .field("validade_segundos", &self.validade_segundos)
            .finish()
    }
}

/// Credencial apresentada pelo celular no comando `parear`.
#[derive(Clone)]
pub enum TentativaPareamento {
    Segredo(String),
    Codigo(String),
}

impl fmt::Debug for TentativaPareamento {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Segredo(_) => f.write_str("TentativaPareamento::Segredo([oculto])"),
            Self::Codigo(_) => f.write_str("TentativaPareamento::Codigo([oculto])"),
        }
    }
}

/// Decisão do usuário na janela do PC sobre um pedido de pareamento pendente.
pub enum DecisaoPareamento {
    Aceito {
        aparelho_id: String,
        chave: ChaveAparelho,
    },
    Recusado,
}

impl fmt::Debug for DecisaoPareamento {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Aceito { aparelho_id, chave } => f
                .debug_struct("DecisaoPareamento::Aceito")
                .field("aparelho_id", aparelho_id)
                .field("chave", chave)
                .finish(),
            Self::Recusado => f.write_str("DecisaoPareamento::Recusado"),
        }
    }
}

/// Resultado imediato ao processar a mensagem `parear`.
pub enum ResultadoInicioPareamento {
    LimiteExcedido,
    Invalido,
    AguardandoConfirmacao {
        pedido_id: String,
        nome: String,
        decisao_rx: oneshot::Receiver<DecisaoPareamento>,
        prazo: Duration,
    },
}

/// Erros ao criar convite ou responder a um pedido de pareamento.
#[derive(Debug, Error)]
pub enum ErroPareamento {
    #[error("falha ao gerar valor aleatório do sistema")]
    Aleatoriedade,
    #[error("pedido de pareamento não encontrado")]
    PedidoNaoEncontrado,
    #[error("o prazo para confirmar o pareamento expirou")]
    PedidoExpirado,
    #[error(transparent)]
    Armazenamento(#[from] ErroArmazenamento),
}

struct PedidoReservado {
    pedido_id: String,
    nome: String,
    expira_em: Instant,
    decisao_tx: oneshot::Sender<DecisaoPareamento>,
}

struct ConviteAtivo {
    segredo_bytes: [u8; TAMANHO_SEGREDO_PAREAMENTO],
    codigo_bytes: [u8; TAMANHO_CODIGO_PAREAMENTO],
    expira_em: Instant,
    tentativas_erradas: u8,
    reservado: Option<PedidoReservado>,
}

struct SessaoAtiva {
    id_sessao: u64,
    aparelho_id: String,
    revogacao_tx: oneshot::Sender<()>,
}

/// Guarda RAII que remove a sessão da tabela ativa quando a conexão WebSocket termina.
pub struct RegistroSessaoAtiva {
    acesso: Arc<ControleAcesso>,
    id_sessao: u64,
}

impl Drop for RegistroSessaoAtiva {
    fn drop(&mut self) {
        if let Ok(mut estado) = self.acesso.estado.lock() {
            estado
                .sessoes_ativas
                .retain(|sessao| sessao.id_sessao != self.id_sessao);
        }
    }
}

struct EstadoInternoAcesso {
    aparelhos: ArmazenamentoAparelhos,
    convite: Option<ConviteAtivo>,
    limitador_pareamento: LimitadorTaxa,
    sessoes_ativas: Vec<SessaoAtiva>,
    proximo_id_sessao: u64,
}

/// Coordena convites, pareamento, autenticação e revogação entre servidores USB e Wi-Fi.
pub struct ControleAcesso {
    estado: Mutex<EstadoInternoAcesso>,
    config: ConfigSeguranca,
}

impl fmt::Debug for ControleAcesso {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ControleAcesso")
            .field("config", &self.config)
            .finish()
    }
}

impl ControleAcesso {
    /// Carrega os aparelhos do caminho informado usando os prazos padrão.
    pub fn novo(caminho_aparelhos: PathBuf) -> Result<Self, ErroPareamento> {
        Self::com_config(caminho_aparelhos, ConfigSeguranca::default())
    }

    /// Carrega os aparelhos do caminho informado com prazos configuráveis.
    pub fn com_config(
        caminho_aparelhos: PathBuf,
        config: ConfigSeguranca,
    ) -> Result<Self, ErroPareamento> {
        let aparelhos = ArmazenamentoAparelhos::carregar(caminho_aparelhos)?;
        Ok(Self {
            estado: Mutex::new(EstadoInternoAcesso {
                aparelhos,
                convite: None,
                limitador_pareamento: LimitadorTaxa::new(
                    LIMITE_TENTATIVAS_PAREAMENTO_POR_MINUTO,
                    Duration::from_secs(60),
                ),
                sessoes_ativas: Vec::new(),
                proximo_id_sessao: 1,
            }),
            config,
        })
    }

    /// Prazo máximo para o cliente autenticar após o `ola`.
    pub fn prazo_autenticacao(&self) -> Duration {
        self.config.prazo_autenticacao
    }

    /// Cria um novo convite de pareamento, invalidando qualquer convite ou pedido anterior.
    ///
    /// Retorna o convite criado e, se havia um pedido pendente, o ID desse pedido recusado.
    pub fn criar_convite(&self) -> Result<(ConviteCriado, Option<String>), ErroPareamento> {
        self.criar_convite_em(Instant::now())
    }

    /// Variante pura para criação de convite com instante explícito.
    pub fn criar_convite_em(
        &self,
        agora: Instant,
    ) -> Result<(ConviteCriado, Option<String>), ErroPareamento> {
        let segredo_bytes = gerar_segredo()?;
        let codigo_bytes = gerar_codigo_crockford()?;

        let segredo = URL_SAFE_NO_PAD.encode(segredo_bytes);
        let codigo = formatar_codigo_crockford(&codigo_bytes);

        let mut estado = self.estado.lock().expect("mutex de acesso não envenenado");
        let pedido_cancelado = descartar_convite(&mut estado.convite);

        estado.convite = Some(ConviteAtivo {
            segredo_bytes,
            codigo_bytes,
            expira_em: agora + self.config.validade_convite,
            tentativas_erradas: 0,
            reservado: None,
        });

        Ok((
            ConviteCriado {
                segredo,
                codigo,
                validade_segundos: self.config.validade_convite.as_secs(),
            },
            pedido_cancelado,
        ))
    }

    /// Cancela o convite ativo e recusa eventual pedido pendente.
    pub fn cancelar_convite(&self) -> Option<String> {
        let mut estado = self.estado.lock().expect("mutex de acesso não envenenado");
        descartar_convite(&mut estado.convite)
    }

    /// Valida uma tentativa de pareamento recebida do celular, usando o instante informado.
    pub fn iniciar_pareamento(
        &self,
        tentativa: TentativaPareamento,
        nome: String,
        agora: Instant,
    ) -> ResultadoInicioPareamento {
        let mut estado = self.estado.lock().expect("mutex de acesso não envenenado");

        if !estado.limitador_pareamento.registrar(agora) {
            return ResultadoInicioPareamento::LimiteExcedido;
        }

        let Some(convite) = estado.convite.as_mut() else {
            return ResultadoInicioPareamento::Invalido;
        };

        if agora >= convite.expira_em {
            descartar_convite(&mut estado.convite);
            return ResultadoInicioPareamento::Invalido;
        }

        if let Some(reservado) = &convite.reservado {
            if agora >= reservado.expira_em {
                descartar_convite(&mut estado.convite);
            }
            return ResultadoInicioPareamento::Invalido;
        }

        if !tentativa_corresponde(convite, &tentativa) {
            convite.tentativas_erradas = convite.tentativas_erradas.saturating_add(1);
            if convite.tentativas_erradas >= MAX_TENTATIVAS_ERRADAS_CONVITE {
                estado.convite = None;
            }
            return ResultadoInicioPareamento::Invalido;
        }

        let Ok(pedido_id) = gerar_pedido_id() else {
            return ResultadoInicioPareamento::Invalido;
        };

        let (decisao_tx, decisao_rx) = oneshot::channel();
        convite.reservado = Some(PedidoReservado {
            pedido_id: pedido_id.clone(),
            nome: nome.clone(),
            expira_em: agora + self.config.prazo_confirmacao,
            decisao_tx,
        });

        ResultadoInicioPareamento::AguardandoConfirmacao {
            pedido_id,
            nome,
            decisao_rx,
            prazo: self.config.prazo_confirmacao,
        }
    }

    /// Aceita ou recusa um pedido de pareamento aguardando confirmação do usuário no PC.
    pub fn responder_pedido(
        &self,
        pedido_id: &str,
        aceitar: bool,
    ) -> Result<Option<ResumoAparelho>, ErroPareamento> {
        self.responder_pedido_em(pedido_id, aceitar, Instant::now())
    }

    /// Variante com instante explícito para testes determinísticos.
    pub fn responder_pedido_em(
        &self,
        pedido_id: &str,
        aceitar: bool,
        agora: Instant,
    ) -> Result<Option<ResumoAparelho>, ErroPareamento> {
        let mut estado = self.estado.lock().expect("mutex de acesso não envenenado");

        let (expirado, nome_aparelho) = {
            let Some(convite) = estado.convite.as_ref() else {
                return Err(ErroPareamento::PedidoNaoEncontrado);
            };
            let Some(reservado) = convite.reservado.as_ref() else {
                return Err(ErroPareamento::PedidoNaoEncontrado);
            };
            if reservado.pedido_id != pedido_id {
                return Err(ErroPareamento::PedidoNaoEncontrado);
            }
            let expirado = agora >= reservado.expira_em || reservado.decisao_tx.is_closed();
            (expirado, reservado.nome.clone())
        };

        if expirado {
            descartar_convite(&mut estado.convite);
            return Err(ErroPareamento::PedidoExpirado);
        }

        if !aceitar {
            descartar_convite(&mut estado.convite);
            return Ok(None);
        }

        let (resumo, chave) = estado
            .aparelhos
            .adicionar(nome_aparelho, agora_unix_segundos())?;

        if let Some(convite) = estado.convite.take()
            && let Some(reservado) = convite.reservado
        {
            let _ = reservado.decisao_tx.send(DecisaoPareamento::Aceito {
                aparelho_id: resumo.aparelho_id.clone(),
                chave,
            });
        }

        Ok(Some(resumo))
    }

    /// Invalida o convite caso o pedido reservado ainda seja o informado.
    pub fn expirar_ou_cancelar_pedido(&self, pedido_id: &str) {
        let mut estado = self.estado.lock().expect("mutex de acesso não envenenado");
        let corresponde = estado
            .convite
            .as_ref()
            .and_then(|c| c.reservado.as_ref())
            .is_some_and(|r| r.pedido_id == pedido_id);
        if corresponde {
            descartar_convite(&mut estado.convite);
        }
    }

    /// Autentica o aparelho pela prova HMAC e registra a sessão ativa atomicamente.
    pub fn autenticar_e_registrar(
        self: &Arc<Self>,
        aparelho_id: &str,
        desafio: &str,
        prova: &str,
    ) -> Option<(
        SessaoAutenticada,
        RegistroSessaoAtiva,
        oneshot::Receiver<()>,
    )> {
        let mut estado = self.estado.lock().expect("mutex de acesso não envenenado");

        let chave = estado.aparelhos.buscar_chave(aparelho_id)?;
        if !verificar_prova_autenticacao(&chave, desafio, prova) {
            return None;
        }

        if let Err(erro) = estado
            .aparelhos
            .registrar_uso(aparelho_id, agora_unix_segundos())
        {
            tracing::warn!(?erro, "não foi possível atualizar último uso do aparelho");
        }

        let id_sessao = estado.proximo_id_sessao;
        estado.proximo_id_sessao += 1;

        let (revogacao_tx, revogacao_rx) = oneshot::channel();
        estado.sessoes_ativas.push(SessaoAtiva {
            id_sessao,
            aparelho_id: aparelho_id.to_owned(),
            revogacao_tx,
        });

        let sessao = SessaoAutenticada::nova(aparelho_id.to_owned(), chave, desafio.to_owned());
        let registro = RegistroSessaoAtiva {
            acesso: Arc::clone(self),
            id_sessao,
        };

        Some((sessao, registro, revogacao_rx))
    }

    /// Lista os aparelhos pareados sem chave secreta.
    pub fn listar_aparelhos(&self) -> Vec<ResumoAparelho> {
        let estado = self.estado.lock().expect("mutex de acesso não envenenado");
        estado.aparelhos.listar()
    }

    /// Revoga um aparelho no arquivo e encerra imediatamente todas as sessões ativas dele.
    pub fn revogar_aparelho(&self, aparelho_id: &str) -> Result<bool, ErroArmazenamento> {
        let mut estado = self.estado.lock().expect("mutex de acesso não envenenado");
        let removido = estado.aparelhos.revogar(aparelho_id)?;

        let mut restantes = Vec::with_capacity(estado.sessoes_ativas.len());
        for sessao in estado.sessoes_ativas.drain(..) {
            if sessao.aparelho_id == aparelho_id {
                let _ = sessao.revogacao_tx.send(());
            } else {
                restantes.push(sessao);
            }
        }
        estado.sessoes_ativas = restantes;

        Ok(removido)
    }
}

fn descartar_convite(convite: &mut Option<ConviteAtivo>) -> Option<String> {
    let anterior = convite.take()?;
    let reservado = anterior.reservado?;
    let pedido_id = reservado.pedido_id;
    let _ = reservado.decisao_tx.send(DecisaoPareamento::Recusado);
    Some(pedido_id)
}

fn tentativa_corresponde(convite: &ConviteAtivo, tentativa: &TentativaPareamento) -> bool {
    match tentativa {
        TentativaPareamento::Segredo(bruto) => {
            let Ok(decodificado) = URL_SAFE_NO_PAD.decode(bruto) else {
                return false;
            };
            let Ok(arr): Result<[u8; TAMANHO_SEGREDO_PAREAMENTO], _> = decodificado.try_into()
            else {
                return false;
            };
            bool::from(convite.segredo_bytes.ct_eq(&arr))
        }
        TentativaPareamento::Codigo(bruto) => {
            let Some(normalizado) = normalizar_codigo_crockford(bruto) else {
                return false;
            };
            bool::from(convite.codigo_bytes.ct_eq(&normalizado))
        }
    }
}

fn gerar_segredo() -> Result<[u8; TAMANHO_SEGREDO_PAREAMENTO], ErroPareamento> {
    let mut bytes = [0_u8; TAMANHO_SEGREDO_PAREAMENTO];
    getrandom::fill(&mut bytes).map_err(|_| ErroPareamento::Aleatoriedade)?;
    Ok(bytes)
}

fn gerar_codigo_crockford() -> Result<[u8; TAMANHO_CODIGO_PAREAMENTO], ErroPareamento> {
    let mut aleatorios = [0_u8; TAMANHO_CODIGO_PAREAMENTO];
    getrandom::fill(&mut aleatorios).map_err(|_| ErroPareamento::Aleatoriedade)?;
    let mut codigo = [0_u8; TAMANHO_CODIGO_PAREAMENTO];
    for (destino, byte) in codigo.iter_mut().zip(aleatorios) {
        // 256 é múltiplo exato de 32: sem viés de módulo.
        *destino = ALFABETO_CROCKFORD[(byte & 0x1F) as usize];
    }
    Ok(codigo)
}

fn gerar_pedido_id() -> Result<String, ErroPareamento> {
    let mut bytes = [0_u8; TAMANHO_ID_PEDIDO];
    getrandom::fill(&mut bytes).map_err(|_| ErroPareamento::Aleatoriedade)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

/// Formata 12 bytes Crockford como `XXXX-XXXX-XXXX`.
pub fn formatar_codigo_crockford(codigo: &[u8; TAMANHO_CODIGO_PAREAMENTO]) -> String {
    let texto = std::str::from_utf8(codigo).expect("alfabeto Crockford é ASCII válido");
    format!("{}-{}-{}", &texto[0..4], &texto[4..8], &texto[8..12])
}

/// Normaliza uma entrada de código digitado (remove `-` e espaços, converte para maiúsculas e
/// valida o alfabeto Crockford sem `I`, `L`, `O`, `U`).
pub fn normalizar_codigo_crockford(entrada: &str) -> Option<[u8; TAMANHO_CODIGO_PAREAMENTO]> {
    let mut saida = [0_u8; TAMANHO_CODIGO_PAREAMENTO];
    let mut indice = 0;

    for byte in entrada.bytes() {
        if byte == b'-' || byte == b' ' {
            continue;
        }
        let maiuscula = byte.to_ascii_uppercase();
        if !ALFABETO_CROCKFORD.contains(&maiuscula) || indice >= TAMANHO_CODIGO_PAREAMENTO {
            return None;
        }
        saida[indice] = maiuscula;
        indice += 1;
    }

    if indice == TAMANHO_CODIGO_PAREAMENTO {
        Some(saida)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn criar_acesso() -> (TempDir, Arc<ControleAcesso>) {
        let dir = TempDir::new().expect("tempdir");
        let acesso = Arc::new(
            ControleAcesso::novo(dir.path().join("aparelhos.json")).expect("controle acesso"),
        );
        (dir, acesso)
    }

    #[test]
    fn codigo_crockford_sem_ambiguos_e_comparacao_case_insensitive_sem_hifen() {
        let (_dir, acesso) = criar_acesso();
        for _ in 0..25 {
            let (convite, _) = acesso.criar_convite().unwrap();
            assert_eq!(convite.codigo().len(), 14);
            assert_eq!(&convite.codigo()[4..5], "-");
            assert_eq!(&convite.codigo()[9..10], "-");
            for c in convite.codigo().chars() {
                assert!(!matches!(c, 'I' | 'L' | 'O' | 'U' | 'i' | 'l' | 'o' | 'u'));
            }
            let limpo = convite.codigo().replace('-', "").to_lowercase();
            assert!(normalizar_codigo_crockford(&limpo).is_some());
        }
        assert!(normalizar_codigo_crockford("ILOU-0000-0000").is_none());
        assert!(normalizar_codigo_crockford("0123-4567").is_none());
    }

    #[test]
    fn convite_expira_apos_120_segundos() {
        let (_dir, acesso) = criar_acesso();
        let t0 = Instant::now();
        let (convite, _) = acesso.criar_convite_em(t0).unwrap();

        assert!(matches!(
            acesso.iniciar_pareamento(
                TentativaPareamento::Segredo(convite.segredo().to_owned()),
                "Celular".to_owned(),
                t0 + VALIDADE_CONVITE
            ),
            ResultadoInicioPareamento::Invalido
        ));
    }

    #[test]
    fn criar_novo_convite_invalida_o_anterior() {
        let (_dir, acesso) = criar_acesso();
        let t0 = Instant::now();
        let (primeiro, _) = acesso.criar_convite_em(t0).unwrap();
        let (segundo, _) = acesso
            .criar_convite_em(t0 + Duration::from_secs(1))
            .unwrap();

        assert!(matches!(
            acesso.iniciar_pareamento(
                TentativaPareamento::Segredo(primeiro.segredo().to_owned()),
                "Celular".to_owned(),
                t0 + Duration::from_secs(2)
            ),
            ResultadoInicioPareamento::Invalido
        ));

        assert!(matches!(
            acesso.iniciar_pareamento(
                TentativaPareamento::Codigo(segundo.codigo().to_lowercase().replace('-', "")),
                "Celular".to_owned(),
                t0 + Duration::from_secs(2)
            ),
            ResultadoInicioPareamento::AguardandoConfirmacao { .. }
        ));
    }

    #[test]
    fn cinco_erros_invalidam_o_convite_ativo() {
        let (_dir, acesso) = criar_acesso();
        let t0 = Instant::now();
        let (convite, _) = acesso.criar_convite_em(t0).unwrap();

        for i in 0..5 {
            assert!(matches!(
                acesso.iniciar_pareamento(
                    TentativaPareamento::Codigo("000000000000".to_owned()),
                    "Celular".to_owned(),
                    t0 + Duration::from_millis(i + 1)
                ),
                ResultadoInicioPareamento::Invalido
            ));
        }

        // Após 5 erros, até o segredo correto é recusado.
        assert!(matches!(
            acesso.iniciar_pareamento(
                TentativaPareamento::Segredo(convite.segredo().to_owned()),
                "Celular".to_owned(),
                t0 + Duration::from_millis(10)
            ),
            ResultadoInicioPareamento::Invalido
        ));
    }

    #[test]
    fn limite_global_de_10_tentativas_por_minuto_com_tempo_puro() {
        let (_dir, acesso) = criar_acesso();
        let t0 = Instant::now();
        let _ = acesso.criar_convite_em(t0).unwrap();

        for i in 0..LIMITE_TENTATIVAS_PAREAMENTO_POR_MINUTO {
            if i == 4 {
                // Recria convite no meio para não ser apenas o convite invalidado.
                let _ = acesso
                    .criar_convite_em(t0 + Duration::from_millis(i as u64))
                    .unwrap();
            }
            let res = acesso.iniciar_pareamento(
                TentativaPareamento::Codigo("000000000000".to_owned()),
                "Celular".to_owned(),
                t0 + Duration::from_millis(i as u64),
            );
            assert!(matches!(res, ResultadoInicioPareamento::Invalido));
        }

        let bloqueado = acesso.iniciar_pareamento(
            TentativaPareamento::Codigo("000000000000".to_owned()),
            "Celular".to_owned(),
            t0 + Duration::from_secs(30),
        );
        assert!(matches!(
            bloqueado,
            ResultadoInicioPareamento::LimiteExcedido
        ));

        // Após 1 minuto, volta a aceitar novas tentativas.
        let (novo, _) = acesso
            .criar_convite_em(t0 + Duration::from_secs(60))
            .unwrap();
        let liberado = acesso.iniciar_pareamento(
            TentativaPareamento::Segredo(novo.segredo().to_owned()),
            "Celular".to_owned(),
            t0 + Duration::from_secs(60),
        );
        assert!(matches!(
            liberado,
            ResultadoInicioPareamento::AguardandoConfirmacao { .. }
        ));
    }

    #[test]
    fn recusa_invalida_convite_e_aceite_consome_convite() {
        let (_dir, acesso) = criar_acesso();
        let t0 = Instant::now();

        // Recusa
        let (convite_1, _) = acesso.criar_convite_em(t0).unwrap();
        let pedido_1 = match acesso.iniciar_pareamento(
            TentativaPareamento::Segredo(convite_1.segredo().to_owned()),
            "Pixel".to_owned(),
            t0 + Duration::from_secs(1),
        ) {
            ResultadoInicioPareamento::AguardandoConfirmacao {
                pedido_id,
                decisao_rx,
                ..
            } => {
                assert!(
                    acesso
                        .responder_pedido_em(&pedido_id, false, t0 + Duration::from_secs(2))
                        .unwrap()
                        .is_none()
                );
                assert!(matches!(
                    decisao_rx.blocking_recv(),
                    Ok(DecisaoPareamento::Recusado)
                ));
                pedido_id
            }
            _ => panic!("esperava aguardando confirmação"),
        };
        assert!(acesso.listar_aparelhos().is_empty());
        assert!(matches!(
            acesso.responder_pedido_em(&pedido_1, true, t0 + Duration::from_secs(3)),
            Err(ErroPareamento::PedidoNaoEncontrado)
        ));

        // Aceite consome o convite
        let (convite_2, _) = acesso
            .criar_convite_em(t0 + Duration::from_secs(4))
            .unwrap();
        match acesso.iniciar_pareamento(
            TentativaPareamento::Codigo(convite_2.codigo().to_owned()),
            "Galaxy".to_owned(),
            t0 + Duration::from_secs(5),
        ) {
            ResultadoInicioPareamento::AguardandoConfirmacao {
                pedido_id,
                decisao_rx,
                ..
            } => {
                let resumo = acesso
                    .responder_pedido_em(&pedido_id, true, t0 + Duration::from_secs(6))
                    .unwrap()
                    .expect("aparelho salvo");
                assert_eq!(resumo.nome, "Galaxy");
                assert!(matches!(
                    decisao_rx.blocking_recv(),
                    Ok(DecisaoPareamento::Aceito { .. })
                ));
            }
            _ => panic!("esperava aguardando confirmação"),
        }

        // Reuso do convite já consumido deve falhar.
        assert!(matches!(
            acesso.iniciar_pareamento(
                TentativaPareamento::Segredo(convite_2.segredo().to_owned()),
                "Outro".to_owned(),
                t0 + Duration::from_secs(7)
            ),
            ResultadoInicioPareamento::Invalido
        ));
    }

    #[test]
    fn debug_nao_expoe_segredo_codigo_ou_chave() {
        let (_dir, acesso) = criar_acesso();
        let (convite, _) = acesso.criar_convite().unwrap();
        let segredo = convite.segredo().to_owned();
        let codigo = convite.codigo().to_owned();

        let dbg_convite = format!("{convite:?}");
        assert!(!dbg_convite.contains(&segredo));
        assert!(!dbg_convite.contains(&codigo));

        let t_seg = TentativaPareamento::Segredo(segredo.clone());
        let t_cod = TentativaPareamento::Codigo(codigo.clone());
        assert!(!format!("{t_seg:?}").contains(&segredo));
        assert!(!format!("{t_cod:?}").contains(&codigo));

        let chave = ChaveAparelho::de_bytes([0xAB; 32]);
        let chave_b64 = chave.como_base64url();
        let decisao = DecisaoPareamento::Aceito {
            aparelho_id: "ap-1".to_owned(),
            chave,
        };
        assert!(!format!("{decisao:?}").contains(&chave_b64));
    }
}
