//! Programa de prova: sobe o servidor HTTP/WebSocket com controle de acesso e imprime toques.

use std::io::ErrorKind;
use std::net::IpAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use decklume_core::{
    ConfigServidor, ControleAcesso, ENDERECO_PADRAO, ErroServidor, EventoPainel, ExecutorSistema,
    GerenciadorLayout, PORTA_PADRAO, caminho_arquivo_padrao, caminho_config_padrao,
    vincular_servidor,
};
use tokio::sync::mpsc;
use tracing::Level;

#[tokio::main]
async fn main() -> ExitCode {
    let _ = tracing_subscriber::fmt()
        .with_max_level(Level::WARN)
        .try_init();

    let config = match ler_argumentos() {
        Ok(cfg) => cfg,
        Err(mensagem) => {
            eprintln!("Erro nos argumentos: {mensagem}");
            eprintln!("Uso: prova [IP] [PORTA] [PASTA_PAINEL]");
            return ExitCode::FAILURE;
        }
    };

    if !config.painel_dir.exists() {
        eprintln!(
            "Aviso: a pasta do painel '{}' não foi encontrada. Gere o build com `npm run build` para abrir a interface no navegador.",
            config.painel_dir.display()
        );
    }

    let caminho_aparelhos = match caminho_arquivo_padrao() {
        Ok(caminho) => caminho,
        Err(erro) => {
            eprintln!("Erro ao localizar pasta de configuração: {erro}");
            return ExitCode::FAILURE;
        }
    };

    let acesso = match ControleAcesso::novo(caminho_aparelhos) {
        Ok(acesso) => Arc::new(acesso),
        Err(erro) => {
            eprintln!("Erro ao carregar aparelhos pareados: {erro}");
            return ExitCode::FAILURE;
        }
    };

    let caminho_config = match caminho_config_padrao() {
        Ok(caminho) => caminho,
        Err(erro) => {
            eprintln!("Erro ao localizar arquivo de configuração: {erro}");
            return ExitCode::FAILURE;
        }
    };

    let layout = match GerenciadorLayout::carregar(caminho_config) {
        Ok(layout) => Arc::new(layout),
        Err(erro) => {
            eprintln!("Erro ao carregar configuração do painel: {erro}");
            return ExitCode::FAILURE;
        }
    };

    let executor = Arc::new(ExecutorSistema::padrao());
    let (emissor, mut receptor) = mpsc::channel::<EventoPainel>(64);

    let servidor = match vincular_servidor(config, emissor, acesso, layout, executor).await {
        Ok(srv) => srv,
        Err(erro) => {
            eprintln!("{}", formatar_erro_servidor(&erro));
            return ExitCode::FAILURE;
        }
    };

    println!(
        "Decklume (prova) disponível em {}",
        servidor.config().url_http()
    );
    println!("Pressione Ctrl+C para encerrar.");

    let tarefa_eventos = tokio::spawn(async move {
        while let Some(evento) = receptor.recv().await {
            match evento {
                EventoPainel::Toque { botao_id, .. } => {
                    println!("toque: {botao_id}");
                }
                EventoPainel::PedidoPareamento { nome, .. } => {
                    println!("pedido de pareamento recebido: {nome}");
                }
                EventoPainel::PedidoPareamentoEncerrado { .. } => {}
                EventoPainel::AparelhoPareado { nome, .. } => {
                    println!("aparelho pareado via USB: {nome}");
                }
            }
        }
    });

    let resultado = servidor.servir_ate(aguardar_ctrl_c()).await;
    tarefa_eventos.abort();

    if let Err(erro) = resultado {
        eprintln!("{}", formatar_erro_servidor(&erro));
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}

fn ler_argumentos() -> Result<ConfigServidor, String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() > 3 {
        return Err(format!(
            "esperados no máximo 3 argumentos (IP, porta e pasta do painel), recebidos {}",
            args.len()
        ));
    }

    let endereco: IpAddr = match args.first() {
        Some(valor) => valor
            .parse()
            .map_err(|_| format!("IP inválido: '{valor}'"))?,
        None => ENDERECO_PADRAO,
    };

    let porta: u16 = match args.get(1) {
        Some(valor) => valor
            .parse()
            .map_err(|_| format!("porta inválida: '{valor}'"))?,
        None => PORTA_PADRAO,
    };

    let painel_dir = match args.get(2) {
        Some(valor) => PathBuf::from(valor),
        None => PathBuf::from("apps/painel/dist"),
    };

    Ok(ConfigServidor::new(endereco, porta, painel_dir))
}

fn formatar_erro_servidor(erro: &ErroServidor) -> String {
    match erro {
        ErroServidor::Configuracao(cfg) => format!("Erro de configuração: {cfg}"),
        ErroServidor::Bind { endereco, fonte } => match fonte.kind() {
            ErrorKind::AddrInUse => format!(
                "Erro: a porta {} em {} já está em uso.",
                endereco.port(),
                endereco.ip()
            ),
            ErrorKind::PermissionDenied => format!(
                "Erro: sem permissão para abrir a porta {} em {}.",
                endereco.port(),
                endereco.ip()
            ),
            _ => format!("Erro ao abrir a porta em {endereco}: {fonte}"),
        },
        ErroServidor::EnderecoLocal(fonte) => {
            format!("Erro ao consultar endereço local: {fonte}")
        }
        ErroServidor::Execucao(fonte) => {
            format!("Erro durante a execução do servidor: {fonte}")
        }
    }
}

async fn aguardar_ctrl_c() {
    if let Err(erro) = tokio::signal::ctrl_c().await {
        eprintln!("Erro ao aguardar sinal Ctrl+C: {erro}");
    }
}
