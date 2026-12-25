import { useSyncExternalStore } from 'react';

const assinar = (avisar: () => void) => {
  document.addEventListener('visibilitychange', avisar);
  return () => document.removeEventListener('visibilitychange', avisar);
};

/** `true` enquanto a janela do PC está visível. */
export const usarVisibilidade = () =>
  useSyncExternalStore(assinar, () => document.visibilityState === 'visible');
