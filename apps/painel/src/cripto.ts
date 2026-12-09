import { hmac } from '@noble/hashes/hmac.js';
import { sha256 } from '@noble/hashes/sha2.js';

const encoder = new TextEncoder();

export function codificarBase64Url(bytes: Uint8Array): string {
  let binario = '';
  for (const byte of bytes) {
    binario += String.fromCharCode(byte);
  }
  return btoa(binario)
    .replace(/\+/g, '-')
    .replace(/\//g, '_')
    .replace(/=+$/g, '');
}

export function decodificarBase64Url(texto: string): Uint8Array | null {
  if (!/^[A-Za-z0-9_-]+$/.test(texto) || texto.length % 4 === 1) {
    return null;
  }
  const pad = (4 - (texto.length % 4)) % 4;
  const base64 = texto.replace(/-/g, '+').replace(/_/g, '/') + '='.repeat(pad);

  try {
    const binario = atob(base64);
    const bytes = new Uint8Array(binario.length);
    for (let i = 0; i < binario.length; i += 1) {
      bytes[i] = binario.charCodeAt(i);
    }
    return bytes;
  } catch {
    return null;
  }
}

export function jsonCanonicoPressionarSemMac(
  botaoId: string,
  seq: number,
  contador: number,
): string {
  return JSON.stringify({
    botaoId,
    contador,
    seq,
    tipo: 'pressionar',
  });
}

export function calcularProvaAutenticacao(
  chaveBytes: Uint8Array,
  desafio: string,
): string {
  const entrada = encoder.encode(`decklume-auth-v1\n${desafio}`);
  return codificarBase64Url(hmac(sha256, chaveBytes, entrada));
}

export function calcularMacPressionar(
  chaveBytes: Uint8Array,
  desafio: string,
  botaoId: string,
  seq: number,
  contador: number,
): string {
  const canonico = jsonCanonicoPressionarSemMac(botaoId, seq, contador);
  const entrada = encoder.encode(
    `decklume-msg-v1\n${desafio}\n${contador}\n${canonico}`,
  );
  return codificarBase64Url(hmac(sha256, chaveBytes, entrada));
}
