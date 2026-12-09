//! Desafio-resposta, JSON canônico, HMAC-SHA256 e estado de sessão autenticada.

use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hmac::{Hmac, KeyInit, Mac};
use serde::Serialize;
use sha2::Sha256;
use subtle::ConstantTimeEq;

use crate::aparelhos::ChaveAparelho;

/// Tamanho do desafio aleatório enviado no `ola` (256 bits).
pub const TAMANHO_DESAFIO: usize = 32;

/// Prefixo de domínio para a prova de autenticação (`HMAC-SHA256`).
pub const PREFIXO_AUTH: &str = "decklume-auth-v1\n";

/// Prefixo de domínio para o MAC de mensagens autenticadas (`HMAC-SHA256`).
pub const PREFIXO_MSG: &str = "decklume-msg-v1\n";

type HmacSha256 = Hmac<Sha256>;

/// Gera um novo desafio aleatório de 32 bytes em base64url sem padding.
pub fn gerar_desafio() -> Result<String, getrandom::Error> {
    let mut bytes = [0_u8; TAMANHO_DESAFIO];
    getrandom::fill(&mut bytes)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

#[derive(Serialize)]
struct PressionarCanonico<'a> {
    #[serde(rename = "botaoId")]
    botao_id: &'a str,
    contador: u64,
    seq: u32,
    tipo: &'static str,
}

/// Serializa a mensagem `pressionar` sem o campo `mac` em JSON canônico:
/// sem espaços extras e com as chaves em ordem alfabética ASCII fixa
/// (`botaoId`, `contador`, `seq`, `tipo`).
pub fn json_canonico_pressionar_sem_mac(botao_id: &str, seq: u32, contador: u64) -> String {
    let valor = PressionarCanonico {
        botao_id,
        contador,
        seq,
        tipo: "pressionar",
    };
    serde_json::to_string(&valor).expect("serialização de PressionarCanonico não deve falhar")
}

/// Calcula `HMAC-SHA256(chave, "decklume-auth-v1\n" + desafio)` em base64url sem padding.
pub fn calcular_prova_autenticacao(chave: &ChaveAparelho, desafio: &str) -> String {
    let bytes = hmac_auth_bytes(chave, desafio);
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Verifica a prova de autenticação em tempo constante (`subtle::ConstantTimeEq`).
pub fn verificar_prova_autenticacao(chave: &ChaveAparelho, desafio: &str, prova_b64: &str) -> bool {
    let Ok(recebida) = URL_SAFE_NO_PAD.decode(prova_b64) else {
        return false;
    };
    let Ok(recebida_arr): Result<[u8; 32], _> = recebida.try_into() else {
        return false;
    };
    let esperado = hmac_auth_bytes(chave, desafio);
    bool::from(esperado.ct_eq(&recebida_arr))
}

/// Calcula `HMAC-SHA256(chave, "decklume-msg-v1\n" + desafio + "\n" + contador + "\n" + json_canonico_sem_mac)`.
pub fn calcular_mac_pressionar(
    chave: &ChaveAparelho,
    desafio: &str,
    botao_id: &str,
    seq: u32,
    contador: u64,
) -> String {
    let bytes = hmac_msg_pressionar_bytes(chave, desafio, botao_id, seq, contador);
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Verifica o MAC de uma mensagem `pressionar` em tempo constante.
pub fn verificar_mac_pressionar(
    chave: &ChaveAparelho,
    desafio: &str,
    botao_id: &str,
    seq: u32,
    contador: u64,
    mac_b64: &str,
) -> bool {
    let Ok(recebido) = URL_SAFE_NO_PAD.decode(mac_b64) else {
        return false;
    };
    let Ok(recebido_arr): Result<[u8; 32], _> = recebido.try_into() else {
        return false;
    };
    let esperado = hmac_msg_pressionar_bytes(chave, desafio, botao_id, seq, contador);
    bool::from(esperado.ct_eq(&recebido_arr))
}

fn hmac_auth_bytes(chave: &ChaveAparelho, desafio: &str) -> [u8; 32] {
    let mut mac =
        HmacSha256::new_from_slice(chave.como_bytes()).expect("HMAC aceita chave de 32 bytes");
    mac.update(PREFIXO_AUTH.as_bytes());
    mac.update(desafio.as_bytes());
    mac.finalize().into_bytes().into()
}

fn hmac_msg_pressionar_bytes(
    chave: &ChaveAparelho,
    desafio: &str,
    botao_id: &str,
    seq: u32,
    contador: u64,
) -> [u8; 32] {
    let canonico = json_canonico_pressionar_sem_mac(botao_id, seq, contador);
    let contador_str = contador.to_string();

    let mut mac =
        HmacSha256::new_from_slice(chave.como_bytes()).expect("HMAC aceita chave de 32 bytes");
    mac.update(PREFIXO_MSG.as_bytes());
    mac.update(desafio.as_bytes());
    mac.update(b"\n");
    mac.update(contador_str.as_bytes());
    mac.update(b"\n");
    mac.update(canonico.as_bytes());
    mac.finalize().into_bytes().into()
}

/// Estado de uma conexão WebSocket já autenticada.
#[derive(Clone)]
pub struct SessaoAutenticada {
    aparelho_id: String,
    chave: ChaveAparelho,
    desafio: String,
    ultimo_contador: u64,
}

impl fmt::Debug for SessaoAutenticada {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessaoAutenticada")
            .field("aparelho_id", &self.aparelho_id)
            .field("chave", &self.chave)
            .field("ultimo_contador", &self.ultimo_contador)
            .finish()
    }
}

impl SessaoAutenticada {
    /// Cria uma nova sessão autenticada para o desafio desta conexão.
    pub fn nova(aparelho_id: String, chave: ChaveAparelho, desafio: String) -> Self {
        Self {
            aparelho_id,
            chave,
            desafio,
            ultimo_contador: 0,
        }
    }

    /// Identificador do aparelho autenticado nesta sessão.
    pub fn aparelho_id(&self) -> &str {
        &self.aparelho_id
    }

    /// Valida contador estritamente crescente (`>= 1` e `> ultimo_contador`) e HMAC da mensagem.
    pub fn validar_pressionar(
        &mut self,
        botao_id: &str,
        seq: u32,
        contador: u64,
        mac: &str,
    ) -> bool {
        if contador <= self.ultimo_contador {
            return false;
        }
        if !verificar_mac_pressionar(&self.chave, &self.desafio, botao_id, seq, contador, mac) {
            return false;
        }
        self.ultimo_contador = contador;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aparelhos::TAMANHO_CHAVE;

    fn chave_vetor() -> ChaveAparelho {
        let mut bytes = [0_u8; TAMANHO_CHAVE];
        for (i, byte) in bytes.iter_mut().enumerate() {
            *byte = i as u8;
        }
        ChaveAparelho::de_bytes(bytes)
    }

    #[test]
    fn json_canonico_mantem_chaves_em_ordem_fixa_sem_espacos() {
        assert_eq!(
            json_canonico_pressionar_sem_mac("teste", 1, 1),
            r#"{"botaoId":"teste","contador":1,"seq":1,"tipo":"pressionar"}"#
        );
        assert_eq!(
            json_canonico_pressionar_sem_mac("btn_01-A", 42, 7),
            r#"{"botaoId":"btn_01-A","contador":7,"seq":42,"tipo":"pressionar"}"#
        );
    }

    #[test]
    fn vetores_hmac_compatibilidade_rust_e_typescript() {
        let chave = chave_vetor();
        assert_eq!(
            chave.como_base64url(),
            "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8"
        );

        let desafio_1 = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
        let prova_1 = "U4XYYl6Fwj7hZgsEDm8vErEAqpH6TaRfXAUFtUEro_4";
        let mac_1 = "kPZ65TN67rmDmb8s0Q0ENzTK23BHFnahlOm3CRQe5Xc";
        assert_eq!(calcular_prova_autenticacao(&chave, desafio_1), prova_1);
        assert_eq!(
            calcular_mac_pressionar(&chave, desafio_1, "teste", 1, 1),
            mac_1
        );
        assert!(verificar_prova_autenticacao(&chave, desafio_1, prova_1));
        assert!(verificar_mac_pressionar(
            &chave, desafio_1, "teste", 1, 1, mac_1
        ));

        let desafio_2 = "dGVzdGUtZGVzYWZpby1kZWNrbHVtZS0xMjM0NTY3ODk";
        let prova_2 = "KzOx0_BIKLj1_DR4tqMVfXz9Y9j9YmbL6RLRHvKoTLs";
        let mac_2 = "v6UWBd1mHQ3iCKSwCPrk33f59hnwEr8Z6Ccn3QfM228";
        assert_eq!(calcular_prova_autenticacao(&chave, desafio_2), prova_2);
        assert_eq!(
            calcular_mac_pressionar(&chave, desafio_2, "btn_01-A", 42, 7),
            mac_2
        );
        assert!(verificar_prova_autenticacao(&chave, desafio_2, prova_2));
        assert!(verificar_mac_pressionar(
            &chave, desafio_2, "btn_01-A", 42, 7, mac_2
        ));
    }

    #[test]
    fn sessao_valida_contador_estritamente_crescente_e_mac() {
        let chave = chave_vetor();
        let desafio = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".to_owned();
        let mut sessao = SessaoAutenticada::nova("ap-1".to_owned(), chave.clone(), desafio.clone());

        // Contador 0 deve ser recusado mesmo com MAC matematicamente válido.
        let mac_zero = calcular_mac_pressionar(&chave, &desafio, "teste", 1, 0);
        assert!(!sessao.validar_pressionar("teste", 1, 0, &mac_zero));

        // Contador 1 válido.
        let mac_1 = calcular_mac_pressionar(&chave, &desafio, "teste", 1, 1);
        assert!(sessao.validar_pressionar("teste", 1, 1, &mac_1));

        // Contador repetido (1) recusado.
        assert!(!sessao.validar_pressionar("teste", 1, 1, &mac_1));

        // Salto crescente (5) aceito.
        let mac_5 = calcular_mac_pressionar(&chave, &desafio, "teste", 2, 5);
        assert!(sessao.validar_pressionar("teste", 2, 5, &mac_5));

        // Contador menor (4) recusado.
        let mac_4 = calcular_mac_pressionar(&chave, &desafio, "teste", 3, 4);
        assert!(!sessao.validar_pressionar("teste", 3, 4, &mac_4));

        // MAC adulterado não avança o contador (6 ainda funciona depois).
        assert!(!sessao.validar_pressionar("teste", 4, 6, &mac_5));
        let mac_6 = calcular_mac_pressionar(&chave, &desafio, "teste", 5, 6);
        assert!(sessao.validar_pressionar("teste", 5, 6, &mac_6));
    }

    #[test]
    fn debug_de_sessao_nao_expoe_chave() {
        let chave = chave_vetor();
        let chave_b64 = chave.como_base64url();
        let sessao = SessaoAutenticada::nova("ap-1".to_owned(), chave, "desafio".to_owned());
        assert!(!format!("{sessao:?}").contains(&chave_b64));
    }
}
