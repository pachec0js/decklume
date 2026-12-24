export type ModoExibicao = 'fullscreen' | 'standalone' | 'minimal-ui' | 'browser';

export function obterModoExibicao(): ModoExibicao {
  const nav =
    typeof navigator !== 'undefined'
      ? (navigator as Navigator & { standalone?: boolean })
      : null;

  if (typeof window !== 'undefined' && typeof window.matchMedia === 'function') {
    const modos: ModoExibicao[] = ['fullscreen', 'standalone', 'minimal-ui'];
    for (const modo of modos) {
      if (window.matchMedia(`(display-mode: ${modo})`).matches) {
        return modo;
      }
    }
  }

  if (nav?.standalone === true) {
    return 'standalone';
  }

  return 'browser';
}

export function estaEmModoStandalone(): boolean {
  const modo = obterModoExibicao();
  return modo === 'standalone' || modo === 'fullscreen';
}

export function suportaFullscreenApi(): boolean {
  if (typeof document === 'undefined') {
    return false;
  }
  const raiz = document.documentElement as HTMLElement & {
    requestFullscreen?: (options?: FullscreenOptions) => Promise<void>;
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

export function ehIos(): boolean {
  if (typeof navigator === 'undefined') {
    return false;
  }
  const ua = navigator.userAgent;
  if (/iPhone|iPad|iPod/i.test(ua)) {
    return true;
  }
  return /Macintosh/i.test(ua) && navigator.maxTouchPoints > 1;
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
