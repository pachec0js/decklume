import type { AcaoBotao, ConfigLayout, ErroComandoLayout, Grade } from './api';

export const MIN_LINHAS = 1;
export const MAX_LINHAS = 6;
export const MIN_COLUNAS = 1;
export const MAX_COLUNAS = 8;
export const MAX_PAGINAS = 20;
export const MAX_CARACTERES_ROTULO = 24;
export const MAX_ARGUMENTOS = 32;
export const MAX_CARACTERES_ARGUMENTO = 1024;
export const MAX_CARACTERES_URL = 2048;

export type TipoAcao = AcaoBotao['tipo'];

export interface RascunhoBotao {
  rotulo: string;
  cor: string;
  tipo: TipoAcao;
  caminho: string;
  argumentosTexto: string;
  url: string;
}

export type ErrosFormularioBotao = Partial<
  Record<'rotulo' | 'cor' | 'caminho' | 'argumentos' | 'url' | 'geral', string>
>;

export function textoImprimivelValido(texto: string, maxChars: number): boolean {
  if (texto.trim().length === 0) return false;
  const chars = Array.from(texto);
  if (chars.length === 0 || chars.length > maxChars) return false;
  return !/[\u0000-\u001F\u007F]/.test(texto);
}

export function corHexValida(cor: string): boolean {
  return /^#[0-9a-fA-F]{6}$/.test(cor);
}

export function caminhoAbsolutoValido(caminho: string): boolean {
  if (caminho.trim().length === 0) return false;
  if (/[\u0000-\u001F\u007F]/.test(caminho)) return false;
  if (caminho.startsWith('/')) return true;
  if (/^[a-zA-Z]:[\\/]/.test(caminho)) return true;
  if (caminho.startsWith('\\\\')) return true;
  return false;
}

export function validarNomePagina(nome: string): string | null {
  if (!textoImprimivelValido(nome, MAX_CARACTERES_ROTULO)) {
    return `O nome da página deve ter de 1 a ${MAX_CARACTERES_ROTULO} caracteres imprimíveis.`;
  }
  return null;
}

export function quebrarArgumentos(texto: string): string[] {
  if (texto.trim().length === 0) {
    return [];
  }
  const linhas = texto.split(/\r?\n/);
  while (linhas.length > 0 && linhas[linhas.length - 1] === '') {
    linhas.pop();
  }
  return linhas;
}

export function validarUrlSite(url: string): string | null {
  if (url.trim().length === 0) {
    return 'Informe o endereço do site.';
  }
  if (Array.from(url).length > MAX_CARACTERES_URL) {
    return `O endereço deve ter no máximo ${MAX_CARACTERES_URL} caracteres.`;
  }
  if (/[\u0000-\u001F\u007F]/.test(url)) {
    return 'O endereço contém caracteres inválidos.';
  }
  try {
    const parsed = new URL(url);
    if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') {
      return 'Apenas endereços http:// ou https:// são permitidos.';
    }
    if (!parsed.hostname) {
      return 'O endereço do site precisa ter um domínio ou IP válido.';
    }
    return null;
  } catch {
    return 'Informe uma URL válida iniciada por http:// ou https://.';
  }
}

export function validarFormularioBotao(
  rascunho: RascunhoBotao,
): { erros: ErrosFormularioBotao; acao: AcaoBotao | null } {
  const erros: ErrosFormularioBotao = {};

  if (!textoImprimivelValido(rascunho.rotulo, MAX_CARACTERES_ROTULO)) {
    erros.rotulo = `O rótulo deve ter de 1 a ${MAX_CARACTERES_ROTULO} caracteres imprimíveis.`;
  }

  if (!corHexValida(rascunho.cor)) {
    erros.cor = 'Escolha uma cor válida no formato #rrggbb.';
  }

  let acao: AcaoBotao | null = null;
  if (rascunho.tipo === 'programa') {
    if (!caminhoAbsolutoValido(rascunho.caminho)) {
      erros.caminho = 'Informe o caminho absoluto do programa.';
    }
    const argumentos = quebrarArgumentos(rascunho.argumentosTexto);
    if (argumentos.length > MAX_ARGUMENTOS) {
      erros.argumentos = `Informe no máximo ${MAX_ARGUMENTOS} argumentos.`;
    } else if (argumentos.some((arg) => arg.includes('\0'))) {
      erros.argumentos = 'Argumentos não podem conter caractere NUL.';
    } else if (
      argumentos.some((arg) => Array.from(arg).length > MAX_CARACTERES_ARGUMENTO)
    ) {
      erros.argumentos = `Cada argumento deve ter no máximo ${MAX_CARACTERES_ARGUMENTO} caracteres.`;
    }
    if (erros.caminho === undefined && erros.argumentos === undefined) {
      acao = { tipo: 'programa', caminho: rascunho.caminho, argumentos };
    }
  } else if (rascunho.tipo === 'site') {
    const erroUrl = validarUrlSite(rascunho.url);
    if (erroUrl !== null) {
      erros.url = erroUrl;
    } else {
      acao = { tipo: 'site', url: rascunho.url };
    }
  } else {
    if (!caminhoAbsolutoValido(rascunho.caminho)) {
      erros.caminho = 'Informe o caminho absoluto da pasta.';
    } else {
      acao = { tipo: 'pasta', caminho: rascunho.caminho };
    }
  }

  if (Object.keys(erros).length > 0) {
    return { erros, acao: null };
  }
  return { erros: {}, acao };
}

export function validarRedimensionamentoGrade(
  layout: ConfigLayout,
  novaGrade: Grade,
): string | null {
  if (
    !Number.isInteger(novaGrade.linhas) ||
    novaGrade.linhas < MIN_LINHAS ||
    novaGrade.linhas > MAX_LINHAS
  ) {
    return `A grade deve ter entre ${MIN_LINHAS} e ${MAX_LINHAS} linhas.`;
  }
  if (
    !Number.isInteger(novaGrade.colunas) ||
    novaGrade.colunas < MIN_COLUNAS ||
    novaGrade.colunas > MAX_COLUNAS
  ) {
    return `A grade deve ter entre ${MIN_COLUNAS} e ${MAX_COLUNAS} colunas.`;
  }
  for (const pagina of layout.paginas) {
    for (const botao of pagina.botoes) {
      if (botao.linha >= novaGrade.linhas || botao.coluna >= novaGrade.colunas) {
        return `Existem botões fora do novo tamanho na página "${pagina.nome}". Remova ou mova esses botões antes.`;
      }
    }
  }
  return null;
}

export function parsearErroComandoLayout(erro: unknown): ErroComandoLayout {
  if (typeof erro === 'object' && erro !== null) {
    const reg = erro as Record<string, unknown>;
    if (typeof reg.mensagem === 'string') {
      return {
        campo: typeof reg.campo === 'string' ? reg.campo : null,
        mensagem: reg.mensagem,
      };
    }
  }
  if (typeof erro === 'string') {
    return { campo: null, mensagem: erro };
  }
  return { campo: null, mensagem: 'Não foi possível salvar a configuração.' };
}

export function corTextoContraste(hex: string): '#04141f' | '#f8fafc' {
  if (!corHexValida(hex)) {
    return '#f8fafc';
  }
  const r = Number.parseInt(hex.slice(1, 3), 16);
  const g = Number.parseInt(hex.slice(3, 5), 16);
  const b = Number.parseInt(hex.slice(5, 7), 16);
  const luminancia = (0.299 * r + 0.587 * g + 0.114 * b) / 255;
  return luminancia > 0.6 ? '#04141f' : '#f8fafc';
}
