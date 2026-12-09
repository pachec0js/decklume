//! Núcleo do servidor local, pareamento, sessões e protocolo do Decklume.

pub mod aparelhos;
pub mod config;
pub mod limitador;
pub mod pareamento;
pub mod protocolo;
pub mod servidor;
pub mod sessao;
pub mod usb;

pub use aparelhos::{
    ArmazenamentoAparelhos, ChaveAparelho, ErroArmazenamento, ResumoAparelho,
    TAMANHO_MAXIMO_NOME_APARELHO, VERSAO_ARQUIVO_APARELHOS, caminho_arquivo_padrao,
    limpar_nome_aparelho,
};
pub use config::{ConfigServidor, ENDERECO_PADRAO, ErroConfiguracao, PORTA_PADRAO};
pub use limitador::{LIMITE_MENSAGENS_POR_SEGUNDO, LimitadorTaxa};
pub use pareamento::{
    ALFABETO_CROCKFORD, ConfigSeguranca, ControleAcesso, ConviteCriado, ConviteUsbCriado,
    DecisaoPareamento, ErroPareamento, LIMITE_TENTATIVAS_PAREAMENTO_POR_MINUTO,
    MAX_TENTATIVAS_ERRADAS_CONVITE, NOME_PADRAO_USB, PRAZO_AUTENTICACAO,
    PRAZO_CONFIRMACAO_PAREAMENTO, ResultadoInicioPareamento, TentativaPareamento, VALIDADE_CONVITE,
};
pub use protocolo::{
    CodigoErroProtocolo, ErroProtocolo, EventoPainel, MensagemCliente, MensagemServidor,
    TAMANHO_MAXIMO_BOTAO_ID, TAMANHO_MAXIMO_MENSAGEM, VERSAO_PROTOCOLO, botao_id_valido,
    interpretar_mensagem_texto, serializar_mensagem_servidor,
};
pub use servidor::{
    ErroServidor, LIMITE_CONEXOES_WS, ServidorVinculado, criar_router, vincular_servidor,
};
pub use sessao::{
    SessaoAutenticada, calcular_mac_pressionar, calcular_prova_autenticacao, gerar_desafio,
    json_canonico_pressionar_sem_mac, verificar_mac_pressionar, verificar_prova_autenticacao,
};
