//! Núcleo do servidor local, pareamento, sessões, layout e ações do Decklume.

pub mod acoes;
pub mod aparelhos;
pub mod config;
pub mod layout;
pub mod limitador;
pub mod pareamento;
mod persistencia;
pub mod protocolo;
pub mod redes_confiaveis;
pub mod servidor;
pub mod sessao;
pub mod teclado;
pub mod usb;

pub use acoes::{ErroAcao, ExecutorAcoes, ExecutorFalso, ExecutorSistema};
pub use aparelhos::{
    ArmazenamentoAparelhos, ChaveAparelho, ErroArmazenamento, ResumoAparelho,
    TAMANHO_MAXIMO_NOME_APARELHO, VERSAO_ARQUIVO_APARELHOS, caminho_arquivo_padrao,
    limpar_nome_aparelho,
};
pub use config::{ConfigServidor, ENDERECO_PADRAO, ErroConfiguracao, PORTA_PADRAO};
pub use layout::{
    AcaoBotao, Atalho, BotaoConfig, BotaoPublico, ConfigLayout, ErroLayout, ErroValidacaoLayout,
    GerenciadorLayout, Grade, LayoutPublico, ModificadorTecla, PaginaConfig, PaginaPublica,
    TeclaAtalho, VERSAO_ARQUIVO_CONFIG, caminho_config_padrao, gerar_id_curto,
    validar_argumentos_programa, validar_atalho, validar_caminho_absoluto, validar_config,
    validar_cor_hex, validar_texto_imprimivel, validar_url_site,
};
pub use limitador::{LIMITE_MENSAGENS_POR_SEGUNDO, LimitadorTaxa};
pub use pareamento::{
    ALFABETO_CROCKFORD, ConfigSeguranca, ControleAcesso, ConviteCriado, ConviteUsbCriado,
    DecisaoPareamento, ErroPareamento, LIMITE_TENTATIVAS_PAREAMENTO_POR_MINUTO,
    MAX_TENTATIVAS_ERRADAS_CONVITE, MotivoEncerramentoSessao, NOME_PADRAO_USB, PRAZO_AUTENTICACAO,
    PRAZO_CONFIRMACAO_PAREAMENTO, ResultadoInicioPareamento, TentativaPareamento, VALIDADE_CONVITE,
};
pub use protocolo::{
    CodigoErroAcao, CodigoErroProtocolo, ErroProtocolo, EventoPainel, MensagemCliente,
    MensagemServidor, TAMANHO_MAXIMO_BOTAO_ID, TAMANHO_MAXIMO_MENSAGEM,
    TAMANHO_MAXIMO_MENSAGEM_SERVIDOR, VERSAO_PROTOCOLO, botao_id_valido,
    interpretar_mensagem_texto, serializar_mensagem_servidor,
};
pub use redes_confiaveis::{
    ArmazenamentoRedesConfiaveis, IdentidadeRede, LIMITE_REDES_CONFIAVEIS, MacGateway,
    VERSAO_ARQUIVO_REDES_CONFIAVEIS, caminho_redes_confiaveis_padrao, validar_sub_rede_ipv4,
};
pub use servidor::{
    ControleSessoesServidor, ErroServidor, LIMITE_CONEXOES_WS, ServidorVinculado, criar_router,
    vincular_servidor,
};
pub use sessao::{
    SessaoAutenticada, calcular_mac_pressionar, calcular_prova_autenticacao, gerar_desafio,
    json_canonico_pressionar_sem_mac, verificar_mac_pressionar, verificar_prova_autenticacao,
};
pub use teclado::{
    DeteccaoSessao, ErroTeclado, EstadoFalhaTeclado, InjetorFalso, InjetorSistema, InjetorTeclas,
    MotivoFalhaTeclado, NOME_ARQUIVO_TOKEN_PORTAL, OrigemDeteccaoSessao, SessaoGrafica,
    caminho_token_portal_padrao, detectar_sessao_grafica, sessao_wayland,
};

/// Inicializa o registro de logs no terminal (idempotente).
pub fn inicializar_logs() {
    let _ = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .try_init();
}

/// Registra no terminal um aviso não sensível sobre o servidor Wi-Fi (nunca com MAC ou convite).
pub fn registrar_aviso_wifi(mensagem: &str) {
    tracing::warn!(erro = %mensagem, "problema no Wi-Fi");
}
