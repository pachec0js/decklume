export type ModoExibicao = 'fullscreen' | 'standalone' | 'minimal-ui' | 'browser';

export function obterModoExibicao(): ModoExibicao {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') {
    return 'browser';
  }

  const modos: ModoExibicao[] = ['fullscreen', 'standalone', 'minimal-ui'];
  for (const modo of modos) {
    if (window.matchMedia(`(display-mode: ${modo})`).matches) {
      return modo;
    }
  }

  const nav = navigator as Navigator & { standalone?: boolean };
  if (nav.standalone === true) {
    return 'standalone';
  }

  return 'browser';
}

export function suportaFullscreenApi(): boolean {
  if (typeof document === 'undefined') {
    return false;
  }
  const raiz = document.documentElement as HTMLElement & {
    requestFullscreen?: () => Promise<void>;
  };
  return (
    typeof raiz?.requestFullscreen === 'function' &&
    document.fullscreenEnabled !== false
  );
}

export function estaEmTelaCheia(): boolean {
  if (typeof document === 'undefined') {
    return false;
  }
  return Boolean(document.fullscreenElement);
}

export function suportaWakeLockApi(): boolean {
  if (typeof navigator === 'undefined') {
    return false;
  }
  return Boolean(
    navigator.wakeLock && typeof navigator.wakeLock.request === 'function',
  );
}

export function ehIphone(): boolean {
  if (typeof navigator === 'undefined') {
    return false;
  }
  return /iPhone/i.test(navigator.userAgent);
}

export function sugerirNomeAparelho(): string {
  if (typeof navigator === 'undefined') {
    return 'Celular';
  }
  const ua = navigator.userAgent;
  if (/iPhone/i.test(ua)) {
    return 'iPhone';
  }
  if (/iPad/i.test(ua)) {
    return 'iPad';
  }
  const android = /Android[^;]*;\s*([^;)]+?)(?:\s+Build\/|\))/i.exec(ua);
  if (android?.[1] !== undefined) {
    const modelo = android[1].trim();
    if (modelo.length > 0 && modelo !== 'K') {
      return modelo.slice(0, 40);
    }
  }
  return 'Celular';
}
