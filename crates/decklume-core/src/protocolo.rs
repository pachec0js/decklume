//! Protocolo de mensagens JSON v2 entre o painel e o servidor.

use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::aparelhos::limpar_nome_aparelho;
use crate::layout::{Grade, LayoutPublico, PaginaPublica};

/// Versão atual do protocolo WebSocket.
pub const VERSAO_PROTOCOLO: u32 = 2;

/// Tamanho máximo permitido para mensagem e frame WebSocket recebidos do cliente (em bytes).
pub const TAMANHO_MAXIMO_MENSAGEM: usize = 4096;

/// Tamanho máximo permitido para mensagem enviada do PC ao celular (256 KiB).
///
/// Apenas mensagens PC → celular (como `layout` com até 20 páginas × 48 botões) usam este teto;
/// o limite de entrada do celular para o PC permanece estritamente em `TAMANHO_MAXIMO_MENSAGEM`.
pub const TAMANHO_MAXIMO_MENSAGEM_SERVIDOR: usize = 262_144;

/// Tamanho máximo permitido para o identificador de um botão.
pub const TAMANHO_MAXIMO_BOTAO_ID: usize = 64;

/// Eventos internos emitidos pelo servidor após validação de pareamento ou toque autenticado.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventoPainel {
    Toque {
        aparelho_id: String,
        botao_id: String,
        seq: u32,
    },
    PedidoPareamento {
        pedido_id: String,
        nome: String,
    },
    PedidoPareamentoEncerrado {
        pedido_id: String,
    },
    AparelhoPareado {
        aparelho_id: String,
        nome: String,
    },
}

/// Mensagem enviada pelo celular para o PC.
#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "tipo", rename_all = "snake_case", deny_unknown_fields)]
pub enum MensagemCliente {
    Parear {
        #[serde(default)]
        segredo: Option<String>,
        #[serde(default)]
        codigo: Option<String>,
        nome: String,
    },
    Autenticar {
        #[serde(rename = "aparelhoId")]
        aparelho_id: String,
        prova: String,
    },
    Pressionar {
        #[serde(rename = "botaoId")]
        botao_id: String,
        seq: u32,
        contador: u64,
        mac: String,
    },
}

impl fmt::Debug for MensagemCliente {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parear { nome, .. } => f
                .debug_struct("Parear")
                .field("credencial", &"[oculta]")
                .field("nome", nome)
                .finish(),
            Self::Autenticar { aparelho_id, .. } => f
                .debug_struct("Autenticar")
                .field("aparelho_id", aparelho_id)
                .field("prova", &"[oculta]")
                .finish(),
            Self::Pressionar {
                botao_id,
                seq,
                contador,
                ..
            } => f
                .debug_struct("Pressionar")
                .field("botao_id", botao_id)
                .field("seq", seq)
                .field("contador", contador)
                .field("mac", &"[oculto]")
                .finish(),
        }
    }
}

/// Códigos de erro enviados ao cliente pelo protocolo WebSocket.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodigoErroProtocolo {
    MensagemInvalida,
    LimiteExcedido,
    PareamentoInvalido,
    PareamentoRecusado,
    PareamentoLimite,
    NaoAutorizado,
    NaoAutenticado,
    MensagemRejeitada,
    DesconectadoPeloPc,
}

/// Códigos genéricos de erro retornados em `resultado` (nunca expõem caminhos, URLs, argumentos ou atalhos).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodigoErroAcao {
    BotaoDesconhecido,
    AcaoFalhou,
    AtalhoIndisponivel,
    Ocupado,
}

/// Mensagem enviada pelo PC para o celular.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "tipo", rename_all = "snake_case", deny_unknown_fields)]
pub enum MensagemServidor {
    Ola {
        #[serde(rename = "versaoProtocolo")]
        versao_protocolo: u32,
        desafio: String,
    },
    AguardandoConfirmacao,
    Pareado {
        #[serde(rename = "aparelhoId")]
        aparelho_id: String,
        chave: String,
    },
    Autenticado,
    Layout {
        revisao: u64,
        grade: Grade,
        paginas: Vec<PaginaPublica>,
    },
    Resultado {
        seq: u32,
        ok: bool,
        #[serde(skip_serializing_if = "Option::is_none", default)]
        erro: Option<CodigoErroAcao>,
    },
    Erro {
        codigo: CodigoErroProtocolo,
    },
}

impl From<LayoutPublico> for MensagemServidor {
    fn from(layout: LayoutPublico) -> Self {
        Self::Layout {
            revisao: layout.revisao,
            grade: layout.grade,
            paginas: layout.paginas,
        }
    }
}

impl fmt::Debug for MensagemServidor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ola {
                versao_protocolo,
                desafio,
            } => f
                .debug_struct("Ola")
                .field("versao_protocolo", versao_protocolo)
                .field("desafio", desafio)
                .finish(),
            Self::AguardandoConfirmacao => f.write_str("AguardandoConfirmacao"),
            Self::Pareado { aparelho_id, .. } => f
                .debug_struct("Pareado")
                .field("aparelho_id", aparelho_id)
                .field("chave", &"[oculta]")
                .finish(),
            Self::Autenticado => f.write_str("Autenticado"),
            Self::Layout {
                revisao,
                grade,
                paginas,
            } => f
                .debug_struct("Layout")
                .field("revisao", revisao)
                .field("grade", grade)
                .field("quantidade_paginas", &paginas.len())
                .finish(),
            Self::Resultado { seq, ok, erro } => f
                .debug_struct("Resultado")
                .field("seq", seq)
                .field("ok", ok)
                .field("erro", erro)
                .finish(),
            Self::Erro { codigo } => f.debug_struct("Erro").field("codigo", codigo).finish(),
        }
    }
}

/// Erros de interpretação das mensagens recebidas do cliente.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ErroProtocolo {
    #[error("mensagem excede o limite de {TAMANHO_MAXIMO_MENSAGEM} bytes")]
    MensagemMuitoGrande,
    #[error("JSON inválido ou incompatível com o protocolo")]
    JsonInvalido,
    #[error("botaoId inválido")]
    BotaoIdInvalido,
    #[error("nome de aparelho inválido")]
    NomeInvalido,
    #[error("quadro binário não é aceito pelo protocolo")]
    QuadroBinario,
}

/// Verifica se o `botaoId` possui de 1 a 64 caracteres em `[A-Za-z0-9_-]`.
pub fn botao_id_valido(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= TAMANHO_MAXIMO_BOTAO_ID
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Interpreta e valida uma mensagem JSON de texto recebida do celular.
pub fn interpretar_mensagem_texto(texto: &str) -> Result<MensagemCliente, ErroProtocolo> {
    if texto.len() > TAMANHO_MAXIMO_MENSAGEM {
        return Err(ErroProtocolo::MensagemMuitoGrande);
    }

    let mut mensagem: MensagemCliente =
        serde_json::from_str(texto).map_err(|_| ErroProtocolo::JsonInvalido)?;

    match &mut mensagem {
        MensagemCliente::Parear {
            segredo,
            codigo,
            nome,
        } => {
            let tem_segredo = segredo.as_deref().is_some_and(|s| !s.is_empty());
            let tem_codigo = codigo.as_deref().is_some_and(|c| !c.is_empty());
            if tem_segredo == tem_codigo
                || (segredo.is_some() && !tem_segredo)
                || (codigo.is_some() && !tem_codigo)
            {
                return Err(ErroProtocolo::JsonInvalido);
            }
            let Some(nome_limpo) = limpar_nome_aparelho(nome) else {
                return Err(ErroProtocolo::NomeInvalido);
            };
            *nome = nome_limpo;
        }
        MensagemCliente::Autenticar { aparelho_id, prova } => {
            if aparelho_id.is_empty() || prova.is_empty() {
                return Err(ErroProtocolo::JsonInvalido);
            }
        }
        MensagemCliente::Pressionar { botao_id, mac, .. } => {
            if !botao_id_valido(botao_id) {
                return Err(ErroProtocolo::BotaoIdInvalido);
            }
            if mac.is_empty() {
                return Err(ErroProtocolo::JsonInvalido);
            }
        }
    }

    Ok(mensagem)
}

/// Serializa uma mensagem do servidor para JSON em texto.
pub fn serializar_mensagem_servidor(msg: &MensagemServidor) -> String {
    serde_json::to_string(msg).expect("serialização de MensagemServidor não deve falhar")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interpreta_mensagens_validas_do_protocolo_v2() {
        let pressionar =
            r#"{"tipo":"pressionar","botaoId":"teste_01-A","seq":42,"contador":1,"mac":"abc"}"#;
        assert_eq!(
            interpretar_mensagem_texto(pressionar),
            Ok(MensagemCliente::Pressionar {
                botao_id: "teste_01-A".to_owned(),
                seq: 42,
                contador: 1,
                mac: "abc".to_owned(),
            })
        );

        let autenticar = r#"{"tipo":"autenticar","aparelhoId":"ap-1","prova":"xyz"}"#;
        assert_eq!(
            interpretar_mensagem_texto(autenticar),
            Ok(MensagemCliente::Autenticar {
                aparelho_id: "ap-1".to_owned(),
                prova: "xyz".to_owned(),
            })
        );

        let parear_segredo = r#"{"tipo":"parear","segredo":"seg-123","nome":"  Pixel \t 8  "}"#;
        assert_eq!(
            interpretar_mensagem_texto(parear_segredo),
            Ok(MensagemCliente::Parear {
                segredo: Some("seg-123".to_owned()),
                codigo: None,
                nome: "Pixel 8".to_owned(),
            })
        );

        let parear_codigo = r#"{"tipo":"parear","codigo":"ABCD-EFGH-JKMN","nome":"iPhone"}"#;
        assert_eq!(
            interpretar_mensagem_texto(parear_codigo),
            Ok(MensagemCliente::Parear {
                segredo: None,
                codigo: Some("ABCD-EFGH-JKMN".to_owned()),
                nome: "iPhone".to_owned(),
            })
        );
    }

    #[test]
    fn aceita_botao_id_nos_limites_de_tamanho() {
        let um_char = r#"{"tipo":"pressionar","botaoId":"a","seq":0,"contador":1,"mac":"m"}"#;
        assert!(interpretar_mensagem_texto(um_char).is_ok());

        let max_id = "A".repeat(TAMANHO_MAXIMO_BOTAO_ID);
        let sessenta_e_quatro = format!(
            r#"{{"tipo":"pressionar","botaoId":"{max_id}","seq":{},"contador":99,"mac":"m"}}"#,
            u32::MAX
        );
        assert!(interpretar_mensagem_texto(&sessenta_e_quatro).is_ok());
    }

    #[test]
    fn recusa_campos_desconhecidos_e_json_invalido() {
        let invalidos = [
            "",
            "{",
            "null",
            "[]",
            r#"{"tipo":"desconhecido","botaoId":"teste","seq":1}"#,
            r#"{"tipo":"pressionar","botaoId":"teste","seq":1,"contador":1,"mac":"m","extra":true}"#,
            r#"{"tipo":"pressionar","botaoId":"teste","seq":1}"#,
            r#"{"tipo":"pressionar","botaoId":"teste","seq":1,"contador":1,"mac":""}"#,
            r#"{"tipo":"pressionar","botaoId":"teste","seq":-1,"contador":1,"mac":"m"}"#,
            r#"{"tipo":"pressionar","botaoId":"teste","seq":1,"contador":-1,"mac":"m"}"#,
            r#"{"tipo":"parear","nome":"Celular"}"#,
            r#"{"tipo":"parear","segredo":"a","codigo":"b","nome":"Celular"}"#,
            r#"{"tipo":"parear","segredo":"","nome":"Celular"}"#,
            r#"{"tipo":"parear","segredo":"a","nome":"Celular","extra":1}"#,
            r#"{"tipo":"autenticar","aparelhoId":"","prova":"x"}"#,
            r#"{"tipo":"autenticar","aparelhoId":"a","prova":"x","extra":1}"#,
        ];

        for entrada in invalidos {
            assert_eq!(
                interpretar_mensagem_texto(entrada),
                Err(ErroProtocolo::JsonInvalido),
                "deveria recusar: {entrada}"
            );
        }
    }

    #[test]
    fn recusa_nome_vazio_no_pareamento() {
        assert_eq!(
            interpretar_mensagem_texto(r#"{"tipo":"parear","codigo":"0123","nome":"   \n\t "}"#),
            Err(ErroProtocolo::NomeInvalido)
        );
    }

    #[test]
    fn recusa_botao_id_invalido() {
        let longo = "a".repeat(TAMANHO_MAXIMO_BOTAO_ID + 1);
        let casos = [
            r#"{"tipo":"pressionar","botaoId":"","seq":1,"contador":1,"mac":"m"}"#.to_owned(),
            format!(
                r#"{{"tipo":"pressionar","botaoId":"{longo}","seq":1,"contador":1,"mac":"m"}}"#
            ),
            r#"{"tipo":"pressionar","botaoId":"com espaco","seq":1,"contador":1,"mac":"m"}"#
                .to_owned(),
            r#"{"tipo":"pressionar","botaoId":"a/b","seq":1,"contador":1,"mac":"m"}"#.to_owned(),
            r#"{"tipo":"pressionar","botaoId":"ação","seq":1,"contador":1,"mac":"m"}"#.to_owned(),
        ];

        for entrada in casos {
            assert_eq!(
                interpretar_mensagem_texto(&entrada),
                Err(ErroProtocolo::BotaoIdInvalido),
                "deveria recusar botaoId em: {entrada}"
            );
        }
    }

    #[test]
    fn recusa_mensagem_acima_do_limite_de_4096_bytes() {
        let padding = " ".repeat(TAMANHO_MAXIMO_MENSAGEM);
        let entrada = format!(
            r#"{{"tipo":"pressionar","botaoId":"teste","seq":1,"contador":1,"mac":"m"}}{padding}"#
        );
        assert!(entrada.len() > TAMANHO_MAXIMO_MENSAGEM);
        assert_eq!(
            interpretar_mensagem_texto(&entrada),
            Err(ErroProtocolo::MensagemMuitoGrande)
        );
    }

    #[test]
    fn serializa_mensagens_do_servidor_no_formato_esperado() {
        assert_eq!(
            serializar_mensagem_servidor(&MensagemServidor::Ola {
                versao_protocolo: VERSAO_PROTOCOLO,
                desafio: "desaf".to_owned(),
            }),
            r#"{"tipo":"ola","versaoProtocolo":2,"desafio":"desaf"}"#
        );
        assert_eq!(
            serializar_mensagem_servidor(&MensagemServidor::AguardandoConfirmacao),
            r#"{"tipo":"aguardando_confirmacao"}"#
        );
        assert_eq!(
            serializar_mensagem_servidor(&MensagemServidor::Pareado {
                aparelho_id: "ap-1".to_owned(),
                chave: "chave-secreta".to_owned(),
            }),
            r#"{"tipo":"pareado","aparelhoId":"ap-1","chave":"chave-secreta"}"#
        );
        assert_eq!(
            serializar_mensagem_servidor(&MensagemServidor::Autenticado),
            r#"{"tipo":"autenticado"}"#
        );
        assert_eq!(
            serializar_mensagem_servidor(&MensagemServidor::Resultado {
                seq: 7,
                ok: true,
                erro: None,
            }),
            r#"{"tipo":"resultado","seq":7,"ok":true}"#
        );
        assert_eq!(
            serializar_mensagem_servidor(&MensagemServidor::Resultado {
                seq: 8,
                ok: false,
                erro: Some(CodigoErroAcao::BotaoDesconhecido),
            }),
            r#"{"tipo":"resultado","seq":8,"ok":false,"erro":"botao_desconhecido"}"#
        );
        assert_eq!(
            serializar_mensagem_servidor(&MensagemServidor::Resultado {
                seq: 9,
                ok: false,
                erro: Some(CodigoErroAcao::AcaoFalhou),
            }),
            r#"{"tipo":"resultado","seq":9,"ok":false,"erro":"acao_falhou"}"#
        );
        assert_eq!(
            serializar_mensagem_servidor(&MensagemServidor::Resultado {
                seq: 10,
                ok: false,
                erro: Some(CodigoErroAcao::AtalhoIndisponivel),
            }),
            r#"{"tipo":"resultado","seq":10,"ok":false,"erro":"atalho_indisponivel"}"#
        );
        assert_eq!(
            serializar_mensagem_servidor(&MensagemServidor::Resultado {
                seq: 11,
                ok: false,
                erro: Some(CodigoErroAcao::Ocupado),
            }),
            r#"{"tipo":"resultado","seq":11,"ok":false,"erro":"ocupado"}"#
        );
        for (codigo, esperado) in [
            (
                CodigoErroProtocolo::MensagemInvalida,
                r#"{"tipo":"erro","codigo":"mensagem_invalida"}"#,
            ),
            (
                CodigoErroProtocolo::LimiteExcedido,
                r#"{"tipo":"erro","codigo":"limite_excedido"}"#,
            ),
            (
                CodigoErroProtocolo::PareamentoInvalido,
                r#"{"tipo":"erro","codigo":"pareamento_invalido"}"#,
            ),
            (
                CodigoErroProtocolo::PareamentoRecusado,
                r#"{"tipo":"erro","codigo":"pareamento_recusado"}"#,
            ),
            (
                CodigoErroProtocolo::PareamentoLimite,
                r#"{"tipo":"erro","codigo":"pareamento_limite"}"#,
            ),
            (
                CodigoErroProtocolo::NaoAutorizado,
                r#"{"tipo":"erro","codigo":"nao_autorizado"}"#,
            ),
            (
                CodigoErroProtocolo::NaoAutenticado,
                r#"{"tipo":"erro","codigo":"nao_autenticado"}"#,
            ),
            (
                CodigoErroProtocolo::MensagemRejeitada,
                r#"{"tipo":"erro","codigo":"mensagem_rejeitada"}"#,
            ),
            (
                CodigoErroProtocolo::DesconectadoPeloPc,
                r#"{"tipo":"erro","codigo":"desconectado_pelo_pc"}"#,
            ),
        ] {
            assert_eq!(
                serializar_mensagem_servidor(&MensagemServidor::Erro { codigo }),
                esperado
            );
        }
    }

    #[test]
    fn debug_de_mensagens_nao_expoe_segredos_ou_chaves() {
        let seg = "segredo-super-sensivel";
        let cod = "ABCD-EFGH-JKMN";
        let chave = "chave-super-sensivel";

        let m1 = MensagemCliente::Parear {
            segredo: Some(seg.to_owned()),
            codigo: None,
            nome: "Cel".to_owned(),
        };
        let m2 = MensagemCliente::Parear {
            segredo: None,
            codigo: Some(cod.to_owned()),
            nome: "Cel".to_owned(),
        };
        let m3 = MensagemServidor::Pareado {
            aparelho_id: "ap".to_owned(),
            chave: chave.to_owned(),
        };

        assert!(!format!("{m1:?}").contains(seg));
        assert!(!format!("{m2:?}").contains(cod));
        assert!(!format!("{m3:?}").contains(chave));
    }

    #[test]
    fn serializa_layout_sem_acao_e_recusa_campo_desconhecido() {
        use crate::layout::{BotaoPublico, PaginaPublica};

        let layout = LayoutPublico {
            revisao: 3,
            grade: Grade {
                linhas: 2,
                colunas: 4,
            },
            paginas: vec![PaginaPublica {
                id: "p1".to_owned(),
                nome: "Principal".to_owned(),
                botoes: vec![BotaoPublico {
                    id: "b1".to_owned(),
                    linha: 0,
                    coluna: 1,
                    rotulo: "Docs".to_owned(),
                    cor: "#0ea5e9".to_owned(),
                }],
            }],
        };

        let json = serializar_mensagem_servidor(&MensagemServidor::from(layout));
        assert!(json.contains(r#""tipo":"layout""#));
        assert!(json.contains(r#""revisao":3"#));
        assert!(!json.contains("acao"));

        let com_extra = r#"{"tipo":"resultado","seq":1,"ok":true,"extra":1}"#;
        assert!(serde_json::from_str::<MensagemServidor>(com_extra).is_err());
    }
}
