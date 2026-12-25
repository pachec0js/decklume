//! Redes locais em que o painel pode ser oferecido, com seleção automática via `netdev`.

use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use decklume_core::{IdentidadeRede, MacGateway};
use netdev::interface::state::OperState;
use netdev::interface::types::InterfaceType;
use serde::Serialize;
use tokio::sync::watch;
use tokio::time::Instant;

/// Tipo físico da interface de rede.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TipoRede {
    Wifi,
    Cabo,
    Outro,
}

impl TipoRede {
    /// Nome amigável exibido na janela do PC.
    pub fn nome_amigavel(self) -> &'static str {
        match self {
            Self::Wifi => "Wi-Fi",
            Self::Cabo => "Cabo de rede",
            Self::Outro => "Rede local",
        }
    }

    /// Ordem de preferência na escolha automática (`wifi` < `cabo` < `outro`).
    pub fn prioridade(self) -> u8 {
        match self {
            Self::Wifi => 0,
            Self::Cabo => 1,
            Self::Outro => 2,
        }
    }
}

/// Dados internos de uma rede candidata. Não deriva `Serialize` para impedir vazamento do MAC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rede {
    pub nome: String,
    pub ip: Ipv4Addr,
    pub sub_rede: String,
    pub tipo: TipoRede,
    pub gateway_ip: Option<Ipv4Addr>,
    pub identidade: Option<IdentidadeRede>,
}

impl Rede {
    /// Nome amigável exibido na janela do PC ("Wi-Fi", "Cabo de rede" ou "Rede local").
    pub fn nome_amigavel(&self) -> &'static str {
        self.tipo.nome_amigavel()
    }

    /// Projeção segura para envio à janela do PC (sem MAC do gateway).
    pub fn publica(&self, confiavel: bool, liberada: bool, rede_id: u64) -> RedePublica {
        RedePublica {
            nome: self.nome.clone(),
            nome_amigavel: self.nome_amigavel().to_owned(),
            ip: self.ip,
            sub_rede: self.sub_rede.clone(),
            tipo: self.tipo,
            confiavel,
            liberada,
            rede_id,
        }
    }
}

/// Projeção pública de uma rede enviada para a janela do PC (nunca contém MAC).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RedePublica {
    pub nome: String,
    pub nome_amigavel: String,
    pub ip: Ipv4Addr,
    pub sub_rede: String,
    pub tipo: TipoRede,
    pub confiavel: bool,
    /// Pode ligar sem perguntar: confiável ou já liberada pelo usuário nesta sessão.
    pub liberada: bool,
    /// Identificador opaco desta rede, válido só nesta execução do app.
    pub rede_id: u64,
}

/// Interfaces virtuais de containers, VMs e VPNs, que um celular na rede local não alcança.
const PREFIXOS_VIRTUAIS: [&str; 12] = [
    "docker",
    "br-",
    "veth",
    "virbr",
    "vEthernet",
    "lxcbr",
    "lxdbr",
    "tailscale",
    "tun",
    "tap",
    "wg",
    "zt",
];

/// Snapshot independente do sistema operacional usado pela filtragem e seleção puras.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterfaceBruta {
    pub nome: String,
    pub nome_amigavel_so: Option<String>,
    pub ativa: bool,
    pub tipo: TipoRede,
    pub virtual_por_tipo: bool,
    pub ipv4: Vec<(Ipv4Addr, u8)>,
    pub gateway_ipv4: Option<Ipv4Addr>,
    pub gateway_mac: Option<MacGateway>,
}

/// Prazo de cada leitura das redes do sistema, contado do início dela.
const PRAZO_LEITURA: Duration = Duration::from_secs(5);
const MENSAGEM_LEITURA_FALHOU: &str = "Não foi possível conferir a rede agora. Tente de novo.";

type FonteRedes = Arc<dyn Fn() -> Vec<Rede> + Send + Sync>;

/// Leitura em andamento ou já concluída. O canal fecha sem valor se ela entrar em pânico.
struct Leitura {
    inicio: Instant,
    resultado: watch::Receiver<Option<Vec<Rede>>>,
}

impl Leitura {
    fn em_andamento(&self) -> bool {
        self.resultado.borrow().is_none() && self.resultado.has_changed().is_ok()
    }
}

/// Lê as redes do sistema fora das threads do runtime, com prazo e uma leitura por vez.
///
/// Quem chama durante uma leitura espera o resultado dela. Uma leitura que estoura o prazo não
/// pode ser interrompida; até ela terminar, toda chamada devolve erro na hora e nenhuma outra
/// começa, para não acumular threads presas.
pub struct LeitorRedes {
    fonte: FonteRedes,
    prazo: Duration,
    ultima: Mutex<Option<Leitura>>,
}

impl LeitorRedes {
    pub fn do_sistema() -> Self {
        Self::com_fonte(Arc::new(ler_do_sistema), PRAZO_LEITURA)
    }

    pub(crate) fn com_fonte(fonte: FonteRedes, prazo: Duration) -> Self {
        Self {
            fonte,
            prazo,
            ultima: Mutex::new(None),
        }
    }

    pub async fn ler(&self) -> Result<Vec<Rede>, String> {
        let (inicio, mut resultado) = self.leitura_atual();
        let espera = resultado.wait_for(Option::is_some);
        match tokio::time::timeout_at(inicio + self.prazo, espera).await {
            Ok(Ok(redes)) => Ok(redes.clone().unwrap_or_default()),
            Ok(Err(_)) | Err(_) => Err(MENSAGEM_LEITURA_FALHOU.to_owned()),
        }
    }

    /// Entra na leitura em andamento ou começa outra.
    fn leitura_atual(&self) -> (Instant, watch::Receiver<Option<Vec<Rede>>>) {
        let mut ultima = self
            .ultima
            .lock()
            .expect("mutex do leitor de redes não envenenado");
        if let Some(leitura) = ultima.as_ref().filter(|leitura| leitura.em_andamento()) {
            return (leitura.inicio, leitura.resultado.clone());
        }
        let (concluir, resultado) = watch::channel(None);
        let inicio = Instant::now();
        let fonte = Arc::clone(&self.fonte);
        tokio::task::spawn_blocking(move || concluir.send_replace(Some(fonte())));
        *ultima = Some(Leitura {
            inicio,
            resultado: resultado.clone(),
        });
        (inicio, resultado)
    }
}

/// Lista as interfaces físicas com IPv4 privado usando `netdev`. Bloqueia a thread.
fn ler_do_sistema() -> Vec<Rede> {
    let brutas: Vec<InterfaceBruta> = netdev::get_interfaces()
        .iter()
        .map(converter_interface_netdev)
        .collect();
    filtrar_redes(&brutas)
}

fn converter_interface_netdev(iface: &netdev::Interface) -> InterfaceBruta {
    let ativa = !iface.is_loopback()
        && iface.is_up()
        && (iface.is_oper_up() || (iface.oper_state == OperState::Unknown && iface.is_running()));
    let virtual_por_tipo = iface.is_loopback()
        || iface.is_tun()
        || matches!(
            iface.if_type,
            InterfaceType::Loopback
                | InterfaceType::Ppp
                | InterfaceType::Slip
                | InterfaceType::ProprietaryVirtual
                | InterfaceType::Tunnel
                | InterfaceType::Bridge
                | InterfaceType::PeerToPeerWireless
        );
    let tipo = match iface.if_type {
        InterfaceType::Wireless80211 => TipoRede::Wifi,
        InterfaceType::Ethernet
        | InterfaceType::GigabitEthernet
        | InterfaceType::FastEthernetT
        | InterfaceType::FastEthernetFx
        | InterfaceType::Ethernet3Megabit => TipoRede::Cabo,
        _ => TipoRede::Outro,
    };
    let ipv4 = iface
        .ipv4
        .iter()
        .map(|net| (net.addr(), net.prefix_len()))
        .collect();
    let gateway_ipv4 = iface.gateway.as_ref().and_then(|g| g.ipv4.first().copied());
    let gateway_mac = gateway_ipv4.and_then(|_| {
        iface
            .gateway
            .as_ref()
            .and_then(|g| MacGateway::de_bytes(g.mac_addr.octets()))
    });

    // Não usa `iface.default`: no Linux a rota padrão pode sair por interface USB (`enx...`).
    InterfaceBruta {
        nome: iface.name.clone(),
        nome_amigavel_so: iface.friendly_name.clone(),
        ativa,
        tipo,
        virtual_por_tipo,
        ipv4,
        gateway_ipv4,
        gateway_mac,
    }
}

/// Calcula a sub-rede IPv4 canônica `<endereco_rede>/<prefixo>` para um IP e tamanho de prefixo.
pub fn calcular_sub_rede(ip: Ipv4Addr, prefixo: u8) -> Option<String> {
    if prefixo > 32 {
        return None;
    }
    let mascara = if prefixo == 0 {
        0_u32
    } else {
        u32::MAX << (32 - prefixo)
    };
    let rede = Ipv4Addr::from(u32::from(ip) & mascara);
    Some(format!("{rede}/{prefixo}"))
}

fn eh_interface_virtual_por_nome(interface: &InterfaceBruta) -> bool {
    let nome_virtual = PREFIXOS_VIRTUAIS
        .iter()
        .any(|prefixo| interface.nome.starts_with(prefixo));
    let amigavel_virtual = interface.nome_amigavel_so.as_deref().is_some_and(|nome| {
        PREFIXOS_VIRTUAIS
            .iter()
            .any(|prefixo| nome.starts_with(prefixo))
    });
    nome_virtual || amigavel_virtual
}

/// Filtra interfaces ativas, físicas e com IPv4 privado (RFC 1918), em ordem determinística.
pub fn filtrar_redes(interfaces: &[InterfaceBruta]) -> Vec<Rede> {
    let mut redes = Vec::new();
    for interface in interfaces {
        if !interface.ativa
            || interface.virtual_por_tipo
            || eh_interface_virtual_por_nome(interface)
        {
            continue;
        }
        let nome = interface
            .nome_amigavel_so
            .as_deref()
            .filter(|texto| !texto.trim().is_empty())
            .unwrap_or(&interface.nome)
            .to_owned();

        for &(ip, prefixo) in &interface.ipv4 {
            if !ip.is_private() {
                continue;
            }
            let Some(sub_rede) = calcular_sub_rede(ip, prefixo) else {
                continue;
            };
            let identidade = interface
                .gateway_ipv4
                .and(interface.gateway_mac)
                .and_then(|mac| IdentidadeRede::nova(mac, &sub_rede));

            redes.push(Rede {
                nome: nome.clone(),
                ip,
                sub_rede,
                tipo: interface.tipo,
                gateway_ip: interface.gateway_ipv4,
                identidade,
            });
        }
    }

    redes.sort_by(|a, b| {
        (
            a.gateway_ip.is_none(),
            a.tipo.prioridade(),
            a.nome.as_str(),
            a.ip,
        )
            .cmp(&(
                b.gateway_ip.is_none(),
                b.tipo.prioridade(),
                b.nome.as_str(),
                b.ip,
            ))
    });
    redes
}

/// Escolhe a rede automática entre as de `filtrar_redes`: com gateway IPv4, `wifi` antes de `cabo`
/// antes de `outro`, desempatando pelo nome da interface. Nunca usa a rota padrão do sistema.
pub fn escolher_automatica(redes: &[Rede]) -> Option<&Rede> {
    redes
        .iter()
        .filter(|rede| rede.gateway_ip.is_some())
        .min_by(|a, b| {
            (a.tipo.prioridade(), a.nome.as_str(), a.ip).cmp(&(
                b.tipo.prioridade(),
                b.nome.as_str(),
                b.ip,
            ))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn iface(
        nome: &str,
        tipo: TipoRede,
        ip: &str,
        prefixo: u8,
        gateway: Option<&str>,
        mac: Option<[u8; 6]>,
    ) -> InterfaceBruta {
        InterfaceBruta {
            nome: nome.to_owned(),
            nome_amigavel_so: None,
            ativa: true,
            tipo,
            virtual_por_tipo: false,
            ipv4: vec![(ip.parse().unwrap(), prefixo)],
            gateway_ipv4: gateway.map(|g| g.parse().unwrap()),
            gateway_mac: mac.and_then(MacGateway::de_bytes),
        }
    }

    #[test]
    fn caso_real_escolhe_wifi_antes_de_cabo_usb_e_ignora_virtuais() {
        let entrada = [
            iface(
                "enx001122334455",
                TipoRede::Cabo,
                "10.42.0.10",
                24,
                Some("10.42.0.1"),
                Some([0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc]),
            ),
            iface(
                "docker0",
                TipoRede::Cabo,
                "172.17.0.1",
                16,
                Some("172.17.0.254"),
                Some([0x02, 0x42, 0xac, 0x11, 0x00, 0x01]),
            ),
            iface("br-abc123", TipoRede::Cabo, "172.18.0.1", 16, None, None),
            iface(
                "lxcbr0",
                TipoRede::Cabo,
                "10.0.3.1",
                24,
                Some("10.0.3.254"),
                Some([0x00, 0x16, 0x3e, 0x00, 0x00, 0x01]),
            ),
            iface(
                "tailscale0",
                TipoRede::Outro,
                "100.100.10.2",
                32,
                Some("100.100.10.1"),
                None,
            ),
            iface(
                "wlo1",
                TipoRede::Wifi,
                "192.168.1.15",
                24,
                Some("192.168.1.1"),
                Some([0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0x01]),
            ),
        ];

        let redes = filtrar_redes(&entrada);
        assert_eq!(redes.len(), 2);
        let escolhida = escolher_automatica(&redes).expect("deveria escolher wlo1");
        assert_eq!(escolhida.nome, "wlo1");
        assert_eq!(escolhida.ip, Ipv4Addr::new(192, 168, 1, 15));
        assert_eq!(escolhida.sub_rede, "192.168.1.0/24");
        assert_eq!(escolhida.tipo, TipoRede::Wifi);
        assert_eq!(escolhida.nome_amigavel(), "Wi-Fi");
        assert!(escolhida.identidade.is_some());
    }

    #[test]
    fn nenhum_candidato_quando_lista_vazia_ou_sem_gateway_ipv4() {
        assert!(escolher_automatica(&filtrar_redes(&[])).is_none());

        let sem_gateway = [
            iface(
                "wlo1",
                TipoRede::Wifi,
                "192.168.1.15",
                24,
                None,
                Some([0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0x01]),
            ),
            iface("enp3s0", TipoRede::Cabo, "192.168.1.20", 24, None, None),
        ];
        let redes = filtrar_redes(&sem_gateway);
        assert_eq!(redes.len(), 2);
        assert!(escolher_automatica(&redes).is_none());

        let mut inativa = iface(
            "wlo1",
            TipoRede::Wifi,
            "192.168.1.15",
            24,
            Some("192.168.1.1"),
            Some([0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0x01]),
        );
        inativa.ativa = false;
        let publica = iface(
            "eth0",
            TipoRede::Cabo,
            "8.8.8.8",
            24,
            Some("8.8.8.1"),
            Some([0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0x02]),
        );
        assert!(escolher_automatica(&filtrar_redes(&[inativa, publica])).is_none());
    }

    #[test]
    fn prioridade_wifi_cabo_outro_e_desempate_por_nome() {
        let outro = iface(
            "aaa0",
            TipoRede::Outro,
            "192.168.10.2",
            24,
            Some("192.168.10.1"),
            None,
        );
        let cabo = iface(
            "enp0s1",
            TipoRede::Cabo,
            "192.168.20.2",
            24,
            Some("192.168.20.1"),
            None,
        );
        let wifi_b = iface(
            "wlan1",
            TipoRede::Wifi,
            "192.168.30.2",
            24,
            Some("192.168.30.1"),
            None,
        );
        let wifi_a = iface(
            "wlan0",
            TipoRede::Wifi,
            "192.168.40.2",
            24,
            Some("192.168.40.1"),
            None,
        );

        let redes = filtrar_redes(&[outro.clone(), cabo.clone(), wifi_b.clone(), wifi_a]);
        assert_eq!(escolher_automatica(&redes).unwrap().nome, "wlan0");

        let sem_wifi = filtrar_redes(&[outro.clone(), cabo]);
        assert_eq!(escolher_automatica(&sem_wifi).unwrap().nome, "enp0s1");

        let so_outro = filtrar_redes(&[outro]);
        assert_eq!(escolher_automatica(&so_outro).unwrap().nome, "aaa0");
    }

    #[test]
    fn filtra_todos_os_prefixos_virtuais_inclusive_por_nome_amigavel() {
        let virtuais = [
            "docker0",
            "br-1234",
            "vethabcd",
            "virbr0",
            "vEthernet (WSL)",
            "lxcbr0",
            "lxdbr0",
            "tailscale0",
            "tun0",
            "tap0",
            "wg0",
            "zt12345",
        ];
        let mut entrada: Vec<InterfaceBruta> = virtuais
            .iter()
            .map(|nome| {
                iface(
                    nome,
                    TipoRede::Cabo,
                    "10.0.0.5",
                    24,
                    Some("10.0.0.1"),
                    Some([0x02, 0x00, 0x00, 0x00, 0x00, 0x01]),
                )
            })
            .collect();
        entrada.push(InterfaceBruta {
            nome: "{GUID}".to_owned(),
            nome_amigavel_so: Some("vEthernet (Default Switch)".to_owned()),
            ativa: true,
            tipo: TipoRede::Cabo,
            virtual_por_tipo: false,
            ipv4: vec![(Ipv4Addr::new(172, 20, 0, 1), 20)],
            gateway_ipv4: Some(Ipv4Addr::new(172, 20, 0, 254)),
            gateway_mac: MacGateway::de_bytes([0x02, 0x00, 0x00, 0x00, 0x00, 0x02]),
        });
        assert!(filtrar_redes(&entrada).is_empty());
    }

    #[test]
    fn mac_zero_ou_ausente_resulta_em_sem_identidade_e_publica_sem_mac() {
        let mac_zero = iface(
            "wlo1",
            TipoRede::Wifi,
            "192.168.1.15",
            24,
            Some("192.168.1.1"),
            Some([0; 6]),
        );
        let mac_ausente = iface(
            "wlan0",
            TipoRede::Wifi,
            "192.168.1.16",
            24,
            Some("192.168.1.1"),
            None,
        );
        let mac_valido = iface(
            "wlan2",
            TipoRede::Wifi,
            "192.168.1.17",
            24,
            Some("192.168.1.1"),
            Some([0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff]),
        );

        let redes = filtrar_redes(&[mac_zero, mac_ausente, mac_valido]);
        assert!(
            redes
                .iter()
                .find(|r| r.nome == "wlo1")
                .unwrap()
                .identidade
                .is_none()
        );
        assert!(
            redes
                .iter()
                .find(|r| r.nome == "wlan0")
                .unwrap()
                .identidade
                .is_none()
        );

        let com_mac = redes.iter().find(|r| r.nome == "wlan2").unwrap();
        assert!(com_mac.identidade.is_some());
        let json = crate::controle::json_para_janela(com_mac.publica(true, true, 1));
        assert!(!json.to_lowercase().contains("aa:bb:cc:dd:ee:ff"));
        assert!(!json.contains("identidade"));
        assert!(!json.contains("mac"));
    }

    #[tokio::test]
    async fn nunca_ha_duas_leituras_ao_mesmo_tempo_mesmo_com_uma_travada() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let (soltar, espera) = std::sync::mpsc::channel::<()>();
        let espera = Mutex::new(espera);
        let ativas = Arc::new(AtomicUsize::new(0));
        let maximo = Arc::new(AtomicUsize::new(0));
        let (ativas_fonte, maximo_fonte) = (Arc::clone(&ativas), Arc::clone(&maximo));
        // Prazo zero: enquanto a leitura não termina, toda chamada já está fora do prazo.
        let mut leitor = LeitorRedes::com_fonte(
            Arc::new(move || {
                let agora = ativas_fonte.fetch_add(1, Ordering::SeqCst) + 1;
                maximo_fonte.fetch_max(agora, Ordering::SeqCst);
                let _ = espera.lock().unwrap().recv();
                ativas_fonte.fetch_sub(1, Ordering::SeqCst);
                Vec::new()
            }),
            Duration::ZERO,
        );
        for _ in 0..20 {
            assert!(leitor.ler().await.is_err());
        }

        // Dentro do prazo, quem chega durante a leitura recebe o resultado dela.
        leitor.prazo = Duration::from_secs(60);
        drop(soltar);
        let (a, b, c) = tokio::join!(leitor.ler(), leitor.ler(), leitor.ler());
        assert!(a.is_ok() && b.is_ok() && c.is_ok());
        assert!(leitor.ler().await.is_ok());
        assert_eq!(maximo.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn panico_na_leitura_vira_erro_e_a_proxima_funciona() {
        let primeira = std::sync::atomic::AtomicBool::new(true);
        let leitor = LeitorRedes::com_fonte(
            Arc::new(move || {
                if primeira.swap(false, std::sync::atomic::Ordering::SeqCst) {
                    panic!("falha simulada");
                }
                Vec::new()
            }),
            PRAZO_LEITURA,
        );
        assert!(leitor.ler().await.is_err());
        assert!(leitor.ler().await.is_ok());
    }
}
