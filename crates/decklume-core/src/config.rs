//! Configuração de rede e validação de segurança do servidor local.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::PathBuf;
use thiserror::Error;

/// Porta padrão do servidor Decklume.
pub const PORTA_PADRAO: u16 = 47800;

/// Endereço padrão (loopback IPv4).
pub const ENDERECO_PADRAO: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

/// Erros possíveis ao validar a configuração do servidor.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ErroConfiguracao {
    #[error("endereço não especificado não é permitido: {0}")]
    EnderecoNaoEspecificado(IpAddr),
    #[error("endereço multicast não é permitido: {0}")]
    EnderecoMulticast(IpAddr),
    #[error("endereço de broadcast não é permitido: {0}")]
    EnderecoBroadcast(Ipv4Addr),
    #[error("endereço IPv4 deve ser loopback ou privado (RFC 1918): {0}")]
    EnderecoIpv4NaoPermitido(Ipv4Addr),
    #[error("endereço IPv6 permitido é apenas ::1: {0}")]
    EnderecoIpv6NaoPermitido(Ipv6Addr),
}

/// Configuração do servidor HTTP e WebSocket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigServidor {
    pub endereco: IpAddr,
    pub porta: u16,
    pub painel_dir: PathBuf,
}

impl Default for ConfigServidor {
    fn default() -> Self {
        Self {
            endereco: ENDERECO_PADRAO,
            porta: PORTA_PADRAO,
            painel_dir: PathBuf::from("apps/painel/dist"),
        }
    }
}

impl ConfigServidor {
    /// Cria uma nova configuração com o endereço, porta e diretório do painel informados.
    pub fn new(endereco: IpAddr, porta: u16, painel_dir: impl Into<PathBuf>) -> Self {
        Self {
            endereco,
            porta,
            painel_dir: painel_dir.into(),
        }
    }

    /// Valida o endereço de escuta conforme as regras de segurança do Decklume.
    ///
    /// Recusa endereços não especificados (`0.0.0.0`, `::`, `::ffff:0.0.0.0`),
    /// multicast, broadcast e qualquer IPv4 fora de loopback ou RFC 1918.
    /// Em IPv6, aceita somente `::1`.
    pub fn validar(&self) -> Result<(), ErroConfiguracao> {
        match self.endereco {
            IpAddr::V4(v4) => validar_ipv4(v4),
            IpAddr::V6(v6) => validar_ipv6(v6),
        }
    }

    /// Retorna o host esperado no cabeçalho `Host`, no formato `<ip>:<porta>` (ou `[<ip>]:<porta>` em IPv6).
    pub fn host_configurado(&self) -> String {
        match self.endereco {
            IpAddr::V4(v4) => format!("{v4}:{}", self.porta),
            IpAddr::V6(v6) => format!("[{v6}]:{}", self.porta),
        }
    }

    /// Indica se o endereço configurado é loopback (`127.0.0.0/8` ou `::1`).
    pub fn eh_loopback(&self) -> bool {
        self.endereco.is_loopback()
    }

    /// Verifica se o valor do cabeçalho `Host` é aceito para esta configuração.
    pub fn host_aceito(&self, host: &str) -> bool {
        if host == self.host_configurado() {
            return true;
        }
        self.eh_loopback() && host == format!("localhost:{}", self.porta)
    }

    /// Monta o valor exato do cabeçalho `Content-Security-Policy` para esta configuração.
    pub fn cabecalho_csp(&self) -> String {
        let host = self.host_configurado();
        if self.eh_loopback() {
            format!(
                "default-src 'self'; connect-src 'self' ws://{host} ws://localhost:{}; img-src 'self' data:; style-src 'self'; frame-ancestors 'none'",
                self.porta
            )
        } else {
            format!(
                "default-src 'self'; connect-src 'self' ws://{host}; img-src 'self' data:; style-src 'self'; frame-ancestors 'none'"
            )
        }
    }

    /// Retorna a URL HTTP base do servidor configurado.
    pub fn url_http(&self) -> String {
        format!("http://{}", self.host_configurado())
    }
}

fn validar_ipv4(v4: Ipv4Addr) -> Result<(), ErroConfiguracao> {
    if v4.is_unspecified() {
        return Err(ErroConfiguracao::EnderecoNaoEspecificado(IpAddr::V4(v4)));
    }
    if v4.is_multicast() {
        return Err(ErroConfiguracao::EnderecoMulticast(IpAddr::V4(v4)));
    }
    if v4.is_broadcast() {
        return Err(ErroConfiguracao::EnderecoBroadcast(v4));
    }
    if v4.is_loopback() || v4.is_private() {
        Ok(())
    } else {
        Err(ErroConfiguracao::EnderecoIpv4NaoPermitido(v4))
    }
}

fn validar_ipv6(v6: Ipv6Addr) -> Result<(), ErroConfiguracao> {
    if v6.is_loopback() {
        return Ok(());
    }
    if v6.is_unspecified() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_unspecified()) {
        return Err(ErroConfiguracao::EnderecoNaoEspecificado(IpAddr::V6(v6)));
    }
    if v6.is_multicast() {
        return Err(ErroConfiguracao::EnderecoMulticast(IpAddr::V6(v6)));
    }
    Err(ErroConfiguracao::EnderecoIpv6NaoPermitido(v6))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config_com(ip: &str) -> ConfigServidor {
        ConfigServidor::new(
            ip.parse().expect("IP válido no teste"),
            PORTA_PADRAO,
            "dist",
        )
    }

    #[test]
    fn aceita_enderecos_loopback_e_privados_rfc1918() {
        let aceitos = [
            "127.0.0.1",
            "127.0.1.1",
            "10.0.0.5",
            "172.16.0.1",
            "172.31.255.254",
            "192.168.1.50",
            "::1",
        ];

        for ip in aceitos {
            assert_eq!(config_com(ip).validar(), Ok(()), "deveria aceitar {ip}");
        }
    }

    #[test]
    fn recusa_enderecos_nao_especificados_multicast_broadcast_e_publicos() {
        let casos = [
            (
                "0.0.0.0",
                ErroConfiguracao::EnderecoNaoEspecificado("0.0.0.0".parse().unwrap()),
            ),
            (
                "::",
                ErroConfiguracao::EnderecoNaoEspecificado("::".parse().unwrap()),
            ),
            (
                "::ffff:0.0.0.0",
                ErroConfiguracao::EnderecoNaoEspecificado("::ffff:0.0.0.0".parse().unwrap()),
            ),
            (
                "224.0.0.1",
                ErroConfiguracao::EnderecoMulticast("224.0.0.1".parse().unwrap()),
            ),
            (
                "ff02::1",
                ErroConfiguracao::EnderecoMulticast("ff02::1".parse().unwrap()),
            ),
            (
                "255.255.255.255",
                ErroConfiguracao::EnderecoBroadcast("255.255.255.255".parse().unwrap()),
            ),
            (
                "8.8.8.8",
                ErroConfiguracao::EnderecoIpv4NaoPermitido("8.8.8.8".parse().unwrap()),
            ),
            (
                "169.254.1.1",
                ErroConfiguracao::EnderecoIpv4NaoPermitido("169.254.1.1".parse().unwrap()),
            ),
            (
                "100.64.0.1",
                ErroConfiguracao::EnderecoIpv4NaoPermitido("100.64.0.1".parse().unwrap()),
            ),
            (
                "172.15.0.1",
                ErroConfiguracao::EnderecoIpv4NaoPermitido("172.15.0.1".parse().unwrap()),
            ),
            (
                "172.32.0.1",
                ErroConfiguracao::EnderecoIpv4NaoPermitido("172.32.0.1".parse().unwrap()),
            ),
            (
                "fe80::1",
                ErroConfiguracao::EnderecoIpv6NaoPermitido("fe80::1".parse().unwrap()),
            ),
            (
                "fc00::1",
                ErroConfiguracao::EnderecoIpv6NaoPermitido("fc00::1".parse().unwrap()),
            ),
            (
                "::ffff:127.0.0.1",
                ErroConfiguracao::EnderecoIpv6NaoPermitido("::ffff:127.0.0.1".parse().unwrap()),
            ),
            (
                "2001:db8::1",
                ErroConfiguracao::EnderecoIpv6NaoPermitido("2001:db8::1".parse().unwrap()),
            ),
        ];

        for (ip, erro_esperado) in casos {
            assert_eq!(config_com(ip).validar(), Err(erro_esperado), "ip {ip}");
        }
    }

    #[test]
    fn host_aceito_respeita_loopback_e_ip_privado() {
        let loopback = config_com("127.0.0.1");
        assert!(loopback.host_aceito("127.0.0.1:47800"));
        assert!(loopback.host_aceito("localhost:47800"));
        assert!(!loopback.host_aceito("127.0.0.1:47801"));
        assert!(!loopback.host_aceito("malicioso.local:47800"));

        let wifi = config_com("192.168.1.25");
        assert!(wifi.host_aceito("192.168.1.25:47800"));
        assert!(!wifi.host_aceito("localhost:47800"));
        assert!(!wifi.host_aceito("127.0.0.1:47800"));
    }

    #[test]
    fn csp_inclui_localhost_apenas_em_loopback() {
        let loopback = config_com("127.0.0.1");
        assert_eq!(
            loopback.cabecalho_csp(),
            "default-src 'self'; connect-src 'self' ws://127.0.0.1:47800 ws://localhost:47800; img-src 'self' data:; style-src 'self'; frame-ancestors 'none'"
        );

        let wifi = config_com("192.168.1.25");
        assert_eq!(
            wifi.cabecalho_csp(),
            "default-src 'self'; connect-src 'self' ws://192.168.1.25:47800; img-src 'self' data:; style-src 'self'; frame-ancestors 'none'"
        );
    }
}
