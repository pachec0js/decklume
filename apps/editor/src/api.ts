import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

export type SituacaoWifi = 'sem_rede' | 'perguntar' | 'desligado' | 'ligado' | 'erro';

export type TipoRede = 'wifi' | 'cabo' | 'outro';

export interface RedeEscolhida {
  nomeAmigavel: string;
  ip: string;
  tipo: TipoRede;
  confiavel: boolean;
  /** Pode ligar sem perguntar: confiável ou já liberada nesta sessão. */
  liberada: boolean;
  /** Identificador opaco da rede, criado pelo backend a cada execução do app. */
  redeId: number;
}

/** `ligar` só vale para rede confiável ou liberada; quem confere é o backend. */
export type IntencaoLigar = 'ligar' | 'so_desta_vez' | 'confiar';

export interface Estado {
  localAtivo: boolean;
  erroLocal: string | null;
  urlWifi: string | null;
  situacaoWifi: SituacaoWifi;
  redeWifi: RedeEscolhida | null;
  erroWifi: string | null;
  /** Muda sempre que o convite mostrado no QR deixa de valer. */
  versaoConvite: number;
  /** Celulares conectados agora pelo Wi-Fi. */
  celularesWifi: number;
  ehWayland: boolean;
  ultimoMotivoFalhaTeclado: string | null;
}

export interface Rede extends RedeEscolhida {
  nome: string;
  subRede: string;
}

export interface ResultadoLigarWifi {
  lembrouRede: boolean;
  aviso: string | null;
  /** Nada foi ligado: esta rede precisa da resposta do usuário. */
  pergunta: RedeEscolhida | null;
}

export interface Aparelho {
  serial: string;
  modelo: string | null;
  estado: 'pronto' | 'nao_autorizado' | 'offline' | 'outro';
  conectado: boolean;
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

export type ModificadorTecla = 'ctrl' | 'alt' | 'shift' | 'super';

export type TeclaAtalho =
  | 'a' | 'b' | 'c' | 'd' | 'e' | 'f' | 'g' | 'h' | 'i' | 'j' | 'k' | 'l' | 'm'
  | 'n' | 'o' | 'p' | 'q' | 'r' | 's' | 't' | 'u' | 'v' | 'w' | 'x' | 'y' | 'z'
  | '0' | '1' | '2' | '3' | '4' | '5' | '6' | '7' | '8' | '9'
  | 'f1' | 'f2' | 'f3' | 'f4' | 'f5' | 'f6' | 'f7' | 'f8' | 'f9' | 'f10' | 'f11' | 'f12'
  | 'f13' | 'f14' | 'f15' | 'f16' | 'f17' | 'f18' | 'f19' | 'f20' | 'f21' | 'f22' | 'f23' | 'f24'
  | 'enter' | 'esc' | 'tab' | 'espaco' | 'backspace' | 'delete' | 'insert'
  | 'home' | 'end' | 'pageup' | 'pagedown' | 'cima' | 'baixo' | 'esquerda' | 'direita'
  | 'printscreen';

export type AcaoBotao =
  | { tipo: 'programa'; caminho: string; argumentos: string[] }
  | { tipo: 'site'; url: string }
  | { tipo: 'pasta'; caminho: string }
  | { tipo: 'atalho'; modificadores: ModificadorTecla[]; tecla: TeclaAtalho };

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
  /** Escolheu o Wi-Fi: liga, pergunta ou mostra o motivo em `estado()`. */
  pedirWifi: () => invoke<void>('pedir_wifi'),
  ligarWifi: (ip: string, intencao: IntencaoLigar, redeId: number) =>
    invoke<ResultadoLigarWifi>('ligar_wifi', { ip, intencao, redeId }),
  desligarWifi: () => invoke<void>('desligar_wifi'),
  esquecerRedeWifi: () => invoke<void>('esquecer_rede_wifi'),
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
  iniciarCapturaTeclado: () => invoke<void>('iniciar_captura_teclado'),
  pararCapturaTeclado: () => invoke<void>('parar_captura_teclado'),
  aoTocar: (tratar: (botaoId: string) => void) =>
    listen<{ botaoId: string }>('toque', (evento) => tratar(evento.payload.botaoId)),
  aoPedirPareamento: (tratar: (pedido: PedidoPareamento) => void) =>
    listen<PedidoPareamento>('pedido_pareamento', (evento) => tratar(evento.payload)),
  aoEncerrarPedidoPareamento: (tratar: (pedidoId: string) => void) =>
    listen<{ pedidoId: string }>('pedido_pareamento_encerrado', (evento) =>
      tratar(evento.payload.pedidoId),
    ),
  aoParearAparelho: (tratar: () => void) => listen('aparelho_pareado', () => tratar()),
  aoAlterarUsb: (tratar: () => void) => listen('usb_alterado', () => tratar()),
  aoAlterarWifi: (tratar: () => void) => listen('wifi_alterado', () => tratar()),
  aoFalharTeclado: (tratar: (motivo: string | null) => void) =>
    listen<{ motivo: string | null }>('falha_teclado', (evento) =>
      tratar(evento.payload.motivo),
    ),
};
