//! Núcleo do servidor local, pareamento, sessões, layout e ações do Decklume.

pub mod acoes;
pub mod aparelhos;
pub mod config;
pub mod layout;
pub mod limitador;
pub mod pareamento;
mod persistencia;
pub mod protocolo;
pub mod servidor;
pub mod sessao;
pub mod usb;

pub use acoes::{ErroAcao, ExecutorAcoes, ExecutorFalso, ExecutorSistema};
pub use aparelhos::{
    ArmazenamentoAparelhos, ChaveAparelho, ErroArmazenamento, ResumoAparelho,
    TAMANHO_MAXIMO_NOME_APARELHO, VERSAO_ARQUIVO_APARELHOS, caminho_arquivo_padrao,
    limpar_nome_aparelho,
};
pub use config::{ConfigServidor, ENDERECO_PADRAO, ErroConfiguracao, PORTA_PADRAO};
pub use layout::{
    AcaoBotao, BotaoConfig, BotaoPublico, ConfigLayout, ErroLayout, ErroValidacaoLayout,
    GerenciadorLayout, Grade, LayoutPublico, PaginaConfig, PaginaPublica, VERSAO_ARQUIVO_CONFIG,
    caminho_config_padrao, gerar_id_curto, validar_argumentos_programa, validar_caminho_absoluto,
    validar_config, validar_cor_hex, validar_texto_imprimivel, validar_url_site,
};
pub use limitador::{LIMITE_MENSAGENS_POR_SEGUNDO, LimitadorTaxa};
pub use pareamento::{
    ALFABETO_CROCKFORD, ConfigSeguranca, ControleAcesso, ConviteCriado, ConviteUsbCriado,
    DecisaoPareamento, ErroPareamento, LIMITE_TENTATIVAS_PAREAMENTO_POR_MINUTO,
    MAX_TENTATIVAS_ERRADAS_CONVITE, NOME_PADRAO_USB, PRAZO_AUTENTICACAO,
    PRAZO_CONFIRMACAO_PAREAMENTO, ResultadoInicioPareamento, TentativaPareamento, VALIDADE_CONVITE,
};
pub use protocolo::{
    CodigoErroAcao, CodigoErroProtocolo, ErroProtocolo, EventoPainel, MensagemCliente,
    MensagemServidor, TAMANHO_MAXIMO_BOTAO_ID, TAMANHO_MAXIMO_MENSAGEM,
    TAMANHO_MAXIMO_MENSAGEM_SERVIDOR, VERSAO_PROTOCOLO, botao_id_valido,
    interpretar_mensagem_texto, serializar_mensagem_servidor,
};
pub use servidor::{
    ErroServidor, LIMITE_CONEXOES_WS, ServidorVinculado, criar_router, vincular_servidor,
};
pub use sessao::{
    SessaoAutenticada, calcular_mac_pressionar, calcular_prova_autenticacao, gerar_desafio,
    json_canonico_pressionar_sem_mac, verificar_mac_pressionar, verificar_prova_autenticacao,
};
