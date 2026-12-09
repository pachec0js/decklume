//! Redes locais em que o painel pode ser oferecido.

use std::net::{IpAddr, Ipv4Addr};

use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Rede {
    pub nome: String,
    pub ip: Ipv4Addr,
}

/// Interfaces virtuais de containers e VMs, que um celular não alcança.
const PREFIXOS_VIRTUAIS: [&str; 5] = ["docker", "br-", "veth", "virbr", "vEthernet"];

pub fn listar() -> Result<Vec<Rede>, String> {
    let interfaces = if_addrs::get_if_addrs()
        .map_err(|erro| format!("Não foi possível listar as redes: {erro}"))?;
    Ok(filtrar(
        interfaces.into_iter().map(|i| (i.name.clone(), i.ip())),
    ))
}

fn filtrar(interfaces: impl Iterator<Item = (String, IpAddr)>) -> Vec<Rede> {
    interfaces
        .filter_map(|(nome, ip)| match ip {
            IpAddr::V4(ip)
                if ip.is_private() && !PREFIXOS_VIRTUAIS.iter().any(|p| nome.starts_with(p)) =>
            {
                Some(Rede { nome, ip })
            }
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mantem_so_ipv4_privado_de_interface_real() {
        let entrada = [
            ("lo", "127.0.0.1"),
            ("wlan0", "192.168.0.5"),
            ("wlan0", "fe80::1"),
            ("docker0", "172.17.0.1"),
            ("tun0", "100.64.0.2"),
            ("ppp0", "8.8.8.8"),
        ]
        .map(|(nome, ip)| (nome.to_owned(), ip.parse().unwrap()));
        let redes = filtrar(entrada.into_iter());
        assert_eq!(
            redes,
            [Rede {
                nome: "wlan0".into(),
                ip: Ipv4Addr::new(192, 168, 0, 5)
            }]
        );
    }
}
