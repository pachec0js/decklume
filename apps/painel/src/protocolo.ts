import { calcularMacPressionar } from './cripto';

export type CodigoErroProtocolo =
  | 'mensagem_invalida'
  | 'limite_excedido'
  | 'pareamento_invalido'
  | 'pareamento_recusado'
  | 'pareamento_limite'
  | 'nao_autorizado'
  | 'nao_autenticado'
  | 'mensagem_rejeitada';

const CODIGOS_ERRO_VALIDOS = new Set<string>([
  'mensagem_invalida',
  'limite_excedido',
  'pareamento_invalido',
  'pareamento_recusado',
  'pareamento_limite',
  'nao_autorizado',
  'nao_autenticado',
  'mensagem_rejeitada',
]);

export type MensagemServidor =
  | { tipo: 'ola'; versaoProtocolo: number; desafio: string }
  | { tipo: 'aguardando_confirmacao' }
  | { tipo: 'pareado'; aparelhoId: string; chave: string }
  | { tipo: 'autenticado' }
  | { tipo: 'resultado'; seq: number; ok: boolean }
  | { tipo: 'erro'; codigo: CodigoErroProtocolo };

export interface MensagemPressionar {
  tipo: 'pressionar';
  botaoId: string;
  seq: number;
  contador: number;
  mac: string;
}

export function montarUrlWebSocket(loc: Pick<Location, 'protocol' | 'host'>): string {
  const protocoloWs = loc.protocol === 'https:' ? 'wss:' : 'ws:';
  return `${protocoloWs}//${loc.host}/ws`;
}

export function serializarParearComSegredo(segredo: string, nome: string): string {
  return JSON.stringify({
    tipo: 'parear',
    segredo,
    nome,
  });
}

export function serializarParearComCodigo(codigo: string, nome: string): string {
  return JSON.stringify({
    tipo: 'parear',
    codigo,
    nome,
  });
}

export function serializarAutenticar(aparelhoId: string, prova: string): string {
  return JSON.stringify({
    tipo: 'autenticar',
    aparelhoId,
    prova,
  });
}

export function serializarPressionarAssinado(
  chaveBytes: Uint8Array,
  desafio: string,
  botaoId: string,
  seq: number,
  contador: number,
): string {
  const mac = calcularMacPressionar(chaveBytes, desafio, botaoId, seq, contador);
  const payload: MensagemPressionar = {
    tipo: 'pressionar',
    botaoId,
    seq,
    contador,
    mac,
  };
  return JSON.stringify(payload);
}

export function interpretarMensagemServidor(dado: unknown): MensagemServidor | null {
  if (typeof dado !== 'object' || dado === null || Array.isArray(dado)) {
    return null;
  }

  const registro = dado as Record<string, unknown>;
  const tipo = registro.tipo;

  if (tipo === 'ola') {
    const versao = registro.versaoProtocolo;
    const desafio = registro.desafio;
    if (
      typeof versao === 'number' &&
      Number.isInteger(versao) &&
      versao >= 2 &&
      typeof desafio === 'string' &&
      desafio.length > 0
    ) {
      return { tipo: 'ola', versaoProtocolo: versao, desafio };
    }
    return null;
  }

  if (tipo === 'aguardando_confirmacao') {
    return { tipo: 'aguardando_confirmacao' };
  }

  if (tipo === 'pareado') {
    const aparelhoId = registro.aparelhoId;
    const chave = registro.chave;
    if (
      typeof aparelhoId === 'string' &&
      aparelhoId.length > 0 &&
      typeof chave === 'string' &&
      chave.length > 0
    ) {
      return { tipo: 'pareado', aparelhoId, chave };
    }
    return null;
  }

  if (tipo === 'autenticado') {
    return { tipo: 'autenticado' };
  }

  if (tipo === 'resultado') {
    const seq = registro.seq;
    const ok = registro.ok;
    if (
      typeof seq === 'number' &&
      Number.isInteger(seq) &&
      seq >= 0 &&
      typeof ok === 'boolean'
    ) {
      return { tipo: 'resultado', seq, ok };
    }
    return null;
  }

  if (tipo === 'erro') {
    const codigo = registro.codigo;
    if (typeof codigo === 'string' && CODIGOS_ERRO_VALIDOS.has(codigo)) {
      return { tipo: 'erro', codigo: codigo as CodigoErroProtocolo };
    }
    return null;
  }

  return null;
}
