import { decodificarBase64Url } from './cripto';

export const CHAVE_STORAGE_APARELHO = 'decklume.aparelho.v1';

export interface CredencialAparelho {
  aparelhoId: string;
  chave: string;
}

export function carregarCredencial(): CredencialAparelho | null {
  if (typeof window === 'undefined') {
    return null;
  }

  let bruto: string | null = null;
  try {
    bruto = window.localStorage.getItem(CHAVE_STORAGE_APARELHO);
  } catch {
    return null;
  }

  if (bruto === null) {
    return null;
  }

  try {
    const parsed: unknown = JSON.parse(bruto);
    if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) {
      return null;
    }
    const registro = parsed as Record<string, unknown>;
    if (
      typeof registro.aparelhoId !== 'string' ||
      registro.aparelhoId.length === 0 ||
      typeof registro.chave !== 'string'
    ) {
      return null;
    }
    const bytes = decodificarBase64Url(registro.chave);
    if (bytes === null || bytes.length !== 32) {
      return null;
    }
    return {
      aparelhoId: registro.aparelhoId,
      chave: registro.chave,
    };
  } catch {
    return null;
  }
}

export function salvarCredencial(credencial: CredencialAparelho): void {
  if (typeof window === 'undefined') {
    return;
  }
  try {
    window.localStorage.setItem(
      CHAVE_STORAGE_APARELHO,
      JSON.stringify(credencial),
    );
  } catch {
    // Ignora falha de armazenamento em modo privado restrito.
  }
}

export function apagarCredencial(): void {
  if (typeof window === 'undefined') {
    return;
  }
  try {
    window.localStorage.removeItem(CHAVE_STORAGE_APARELHO);
  } catch {
    // Ignora falha de armazenamento.
  }
}

export function extrairSegredoDoFragmento(hash: string): string | null {
  if (!hash.startsWith('#')) {
    return null;
  }
  const partes = hash.slice(1).split('&');
  for (const parte of partes) {
    const [chave, valor] = parte.split('=');
    if (
      chave === 'p' &&
      valor !== undefined &&
      /^[A-Za-z0-9_-]{16,128}$/.test(valor)
    ) {
      return valor;
    }
  }
  return null;
}

export function apagarFragmentoDaUrl(): void {
  if (typeof window === 'undefined' || !window.location.hash) {
    return;
  }
  const urlLimpa = `${window.location.pathname}${window.location.search}`;
  window.history.replaceState(null, '', urlLimpa);
}
