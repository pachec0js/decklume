import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

export interface Estado {
  localAtivo: boolean;
  erroLocal: string | null;
  urlWifi: string | null;
}

export interface Rede {
  nome: string;
  ip: string;
}

export interface Aparelho {
  serial: string;
  modelo: string | null;
  estado: 'pronto' | 'nao_autorizado' | 'offline' | 'outro';
}

export interface ConvitePareamento {
  url: string;
  codigo: string;
  qrSvg: string;
  validadeSegundos: number;
}

export interface AparelhoPareado {
  aparelhoId: string;
  nome: string;
  criadoEm: number;
  ultimoUsoEm: number;
}

export interface PedidoPareamento {
  pedidoId: string;
  nome: string;
}

export interface Grade {
  linhas: number;
  colunas: number;
}

export type AcaoBotao =
  | { tipo: 'programa'; caminho: string; argumentos: string[] }
  | { tipo: 'site'; url: string }
  | { tipo: 'pasta'; caminho: string };

export interface BotaoConfig {
  id: string;
  linha: number;
  coluna: number;
  rotulo: string;
  cor: string;
  acao: AcaoBotao;
}

export interface PaginaConfig {
  id: string;
  nome: string;
  botoes: BotaoConfig[];
}

export interface ConfigLayout {
  grade: Grade;
  paginas: PaginaConfig[];
}

export interface ErroComandoLayout {
  campo: string | null;
  mensagem: string;
}

export const api = {
  estado: () => invoke<Estado>('estado'),
  listarRedes: () => invoke<Rede[]>('listar_redes'),
  ligarWifi: (ip: string) => invoke<void>('ligar_wifi', { ip }),
  desligarWifi: () => invoke<void>('desligar_wifi'),
  listarUsb: () => invoke<Aparelho[]>('listar_usb'),
  conectarUsb: (serial: string) => invoke<void>('conectar_usb', { serial }),
  desconectarUsb: (serial: string) => invoke<void>('desconectar_usb', { serial }),
  criarConvite: () => invoke<ConvitePareamento>('criar_convite'),
  cancelarConvite: () => invoke<void>('cancelar_convite'),
  responderPareamento: (pedidoId: string, aceitar: boolean) =>
    invoke<AparelhoPareado | null>('responder_pareamento', { pedidoId, aceitar }),
  listarAparelhos: () => invoke<AparelhoPareado[]>('listar_aparelhos'),
  revogarAparelho: (aparelhoId: string) => invoke<void>('revogar_aparelho', { aparelhoId }),
  obterLayout: () => invoke<ConfigLayout>('obter_layout'),
  salvarLayout: (layout: ConfigLayout) => invoke<ConfigLayout>('salvar_layout', { layout }),
  testarBotao: (botaoId: string) => invoke<void>('testar_botao', { botaoId }),
  aoTocar: (tratar: (botaoId: string) => void) =>
    listen<{ botaoId: string }>('toque', (evento) => tratar(evento.payload.botaoId)),
  aoPedirPareamento: (tratar: (pedido: PedidoPareamento) => void) =>
    listen<PedidoPareamento>('pedido_pareamento', (evento) => tratar(evento.payload)),
  aoEncerrarPedidoPareamento: (tratar: (pedidoId: string) => void) =>
    listen<{ pedidoId: string }>('pedido_pareamento_encerrado', (evento) =>
      tratar(evento.payload.pedidoId),
    ),
  aoParearAparelho: (tratar: () => void) => listen('aparelho_pareado', () => tratar()),
};
