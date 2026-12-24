import { calcularMacPressionar } from './cripto';

export type CodigoErroProtocolo =
  | 'mensagem_invalida'
  | 'limite_excedido'
  | 'pareamento_invalido'
  | 'pareamento_recusado'
  | 'pareamento_limite'
  | 'nao_autorizado'
  | 'nao_autenticado'
  | 'mensagem_rejeitada'
  | 'desconectado_pelo_pc';

const CODIGOS_ERRO_VALIDOS = new Set<string>([
  'mensagem_invalida',
  'limite_excedido',
  'pareamento_invalido',
  'pareamento_recusado',
  'pareamento_limite',
  'nao_autorizado',
  'nao_autenticado',
  'mensagem_rejeitada',
  'desconectado_pelo_pc',
]);

export type CodigoErroAcao =
  | 'botao_desconhecido'
  | 'acao_falhou'
  | 'atalho_indisponivel'
  | 'ocupado';

const CODIGOS_ERRO_ACAO_VALIDOS = new Set<string>([
  'botao_desconhecido',
  'acao_falhou',
  'atalho_indisponivel',
  'ocupado',
]);

export interface GradePainel {
  linhas: number;
  colunas: number;
}

export interface BotaoPainel {
  id: string;
  linha: number;
  coluna: number;
  rotulo: string;
  cor: string;
}

export interface PaginaPainel {
  id: string;
  nome: string;
  botoes: BotaoPainel[];
}

export interface LayoutPainel {
  revisao: number;
  grade: GradePainel;
  paginas: PaginaPainel[];
}

export type MensagemServidor =
  | { tipo: 'ola'; versaoProtocolo: number; desafio: string }
  | { tipo: 'aguardando_confirmacao' }
  | { tipo: 'pareado'; aparelhoId: string; chave: string }
  | { tipo: 'autenticado' }
  | ({ tipo: 'layout' } & LayoutPainel)
  | { tipo: 'resultado'; seq: number; ok: boolean; erro?: CodigoErroAcao }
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

  if (tipo === 'layout') {
    const layout = interpretarLayout(registro);
    if (layout === null) {
      return null;
    }
    return { tipo: 'layout', ...layout };
  }

  if (tipo === 'resultado') {
    const seq = registro.seq;
    const ok = registro.ok;
    const erro = registro.erro;
    if (
      typeof seq === 'number' &&
      Number.isInteger(seq) &&
      seq >= 0 &&
      typeof ok === 'boolean'
    ) {
      if (erro === undefined) {
        return { tipo: 'resultado', seq, ok };
      }
      if (typeof erro === 'string' && CODIGOS_ERRO_ACAO_VALIDOS.has(erro)) {
        return {
          tipo: 'resultado',
          seq,
          ok,
          erro: erro as CodigoErroAcao,
        };
      }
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

function interpretarLayout(registro: Record<string, unknown>): LayoutPainel | null {
  const revisao = registro.revisao;
  if (typeof revisao !== 'number' || !Number.isInteger(revisao) || revisao < 1) {
    return null;
  }

  const gradeRaw = registro.grade;
  if (typeof gradeRaw !== 'object' || gradeRaw === null || Array.isArray(gradeRaw)) {
    return null;
  }
  const gradeObj = gradeRaw as Record<string, unknown>;
  const linhas = gradeObj.linhas;
  const colunas = gradeObj.colunas;
  if (
    typeof linhas !== 'number' ||
    !Number.isInteger(linhas) ||
    linhas < 1 ||
    linhas > 6 ||
    typeof colunas !== 'number' ||
    !Number.isInteger(colunas) ||
    colunas < 1 ||
    colunas > 8
  ) {
    return null;
  }

  const paginasRaw = registro.paginas;
  if (!Array.isArray(paginasRaw) || paginasRaw.length < 1 || paginasRaw.length > 20) {
    return null;
  }

  const paginas: PaginaPainel[] = [];
  for (const pagItem of paginasRaw) {
    if (typeof pagItem !== 'object' || pagItem === null || Array.isArray(pagItem)) {
      return null;
    }
    const pagObj = pagItem as Record<string, unknown>;
    const id = pagObj.id;
    const nome = pagObj.nome;
    const botoesRaw = pagObj.botoes;
    if (
      typeof id !== 'string' ||
      id.length === 0 ||
      typeof nome !== 'string' ||
      nome.length === 0 ||
      !Array.isArray(botoesRaw)
    ) {
      return null;
    }

    const botoes: BotaoPainel[] = [];
    for (const botItem of botoesRaw) {
      if (typeof botItem !== 'object' || botItem === null || Array.isArray(botItem)) {
        return null;
      }
      const botObj = botItem as Record<string, unknown>;
      const botId = botObj.id;
      const linha = botObj.linha;
      const coluna = botObj.coluna;
      const rotulo = botObj.rotulo;
      const cor = botObj.cor;
      if (
        typeof botId !== 'string' ||
        botId.length === 0 ||
        typeof linha !== 'number' ||
        !Number.isInteger(linha) ||
        linha < 0 ||
        linha >= linhas ||
        typeof coluna !== 'number' ||
        !Number.isInteger(coluna) ||
        coluna < 0 ||
        coluna >= colunas ||
        typeof rotulo !== 'string' ||
        rotulo.length === 0 ||
        typeof cor !== 'string' ||
        !/^#[0-9a-fA-F]{6}$/.test(cor)
      ) {
        return null;
      }
      botoes.push({ id: botId, linha, coluna, rotulo, cor });
    }

    paginas.push({ id, nome, botoes });
  }

  return {
    revisao,
    grade: { linhas, colunas },
    paginas,
  };
}
