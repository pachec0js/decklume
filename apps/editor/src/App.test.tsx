import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { App } from './App';
import { api, type Aparelho, type Estado, type Rede } from './api';

vi.mock('./api', () => ({
  api: {
    estado: vi.fn(),
    listarRedes: vi.fn(),
    pedirWifi: vi.fn(),
    ligarWifi: vi.fn(),
    desligarWifi: vi.fn(),
    esquecerRedeWifi: vi.fn(),
    listarUsb: vi.fn(),
    conectarUsb: vi.fn(),
    desconectarUsb: vi.fn(),
    criarConvite: vi.fn(),
    cancelarConvite: vi.fn(),
    responderPareamento: vi.fn(),
    listarAparelhos: vi.fn(),
    revogarAparelho: vi.fn(),
    obterLayout: vi.fn(),
    salvarLayout: vi.fn(),
    testarBotao: vi.fn(),
    iniciarCapturaTeclado: vi.fn(),
    pararCapturaTeclado: vi.fn(),
    aoTocar: vi.fn(),
    aoPedirPareamento: vi.fn(),
    aoEncerrarPedidoPareamento: vi.fn(),
    aoParearAparelho: vi.fn(),
    aoAlterarUsb: vi.fn(),
    aoAlterarWifi: vi.fn(),
    aoFalharTeclado: vi.fn(),
  },
}));

const falsa = vi.mocked(api);
const casa: Rede = {
  nome: 'wlan0',
  nomeAmigavel: 'Wi-Fi',
  ip: '192.168.0.5',
  subRede: '192.168.0.0/24',
  tipo: 'wifi',
  confiavel: true,
  liberada: true,
  redeId: 1,
};
const cabo: Rede = {
  nome: 'eth0',
  nomeAmigavel: 'Cabo de rede',
  ip: '10.0.0.7',
  subRede: '10.0.0.0/24',
  tipo: 'cabo',
  confiavel: false,
  liberada: false,
  redeId: 2,
};
const ativo: Estado = {
  localAtivo: true,
  erroLocal: null,
  urlWifi: null,
  situacaoWifi: 'desligado',
  redeWifi: casa,
  erroWifi: null,
  versaoConvite: 1,
  celularesWifi: 0,
  ehWayland: false,
  ultimoMotivoFalhaTeclado: null,
};
const ligado: Estado = {
  ...ativo,
  situacaoWifi: 'ligado',
  urlWifi: 'http://192.168.0.5:47800',
};
const cancelar = vi.fn();
const cancelarWifi = vi.fn();
const cancelarPedido = vi.fn();
const cancelarEncerramento = vi.fn();
const cancelarPareado = vi.fn();
const cancelarUsb = vi.fn();
const cancelarFalhaTeclado = vi.fn();

beforeEach(() => {
  vi.resetAllMocks();
  falsa.estado.mockResolvedValue(ativo);
  falsa.listarRedes.mockResolvedValue([casa, cabo]);
  falsa.listarUsb.mockResolvedValue([
    { serial: 'ABC', modelo: 'SM A155M', estado: 'pronto', conectado: false },
    { serial: 'DEF', modelo: null, estado: 'nao_autorizado', conectado: false },
  ]);
  falsa.listarAparelhos.mockResolvedValue([]);
  falsa.aoTocar.mockResolvedValue(cancelar);
  falsa.aoPedirPareamento.mockResolvedValue(cancelarPedido);
  falsa.aoEncerrarPedidoPareamento.mockResolvedValue(cancelarEncerramento);
  falsa.aoParearAparelho.mockResolvedValue(cancelarPareado);
  falsa.aoAlterarUsb.mockResolvedValue(cancelarUsb);
  falsa.aoAlterarWifi.mockResolvedValue(cancelarWifi);
  falsa.aoFalharTeclado.mockResolvedValue(cancelarFalhaTeclado);
  falsa.pedirWifi.mockResolvedValue(undefined);
  falsa.cancelarConvite.mockResolvedValue(undefined);
  falsa.ligarWifi.mockResolvedValue({
    lembrouRede: false,
    aviso: null,
    pergunta: null,
  });
  falsa.desligarWifi.mockResolvedValue(undefined);
  falsa.esquecerRedeWifi.mockResolvedValue(undefined);
  falsa.conectarUsb.mockResolvedValue(undefined);
  falsa.desconectarUsb.mockResolvedValue(undefined);
  falsa.criarConvite.mockResolvedValue({
    url: 'http://192.168.0.5:47800/#p=segredo',
    codigo: 'ABCD-EFGH-JKMN',
    qrSvg: '<svg xmlns="http://www.w3.org/2000/svg"></svg>',
    validadeSegundos: 120,
  });
  falsa.responderPareamento.mockResolvedValue(null);
  falsa.revogarAparelho.mockResolvedValue(undefined);
  falsa.obterLayout.mockResolvedValue({
    grade: { linhas: 3, colunas: 5 },
    paginas: [{ id: 'principal', nome: 'Principal', botoes: [] }],
  });
  falsa.salvarLayout.mockImplementation(async (layout) => layout);
  falsa.testarBotao.mockResolvedValue(undefined);
  falsa.iniciarCapturaTeclado.mockResolvedValue(undefined);
  falsa.pararCapturaTeclado.mockResolvedValue(undefined);
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const abrir = async () => {
  const tela = render(<App />);
  await screen.findByText(/^Servidor (ativo|parado)$/);
  return tela;
};
const botao = (name: string) => screen.getByRole<HTMLButtonElement>('button', { name });
const CABO = 'Pelo cabo (Android)';
const WIFI = 'Pelo Wi-Fi, com QR Code (Android e iPhone)';
const abrirCabo = async () => {
  const tela = await abrir();
  fireEvent.click(botao(CABO));
  await screen.findByText('SM A155M');
  return tela;
};

it('conecta e desconecta o celular pronto mostrando só o botão adequado e orienta o não autorizado', async () => {
  await abrirCabo();
  expect(screen.getByText('Autorize a depuração USB na tela do celular')).toBeTruthy();
  expect(screen.getAllByRole('button', { name: 'Conectar' })).toHaveLength(1);
  expect(screen.queryByRole('button', { name: 'Desconectar' })).toBeNull();

  falsa.listarUsb.mockResolvedValue([
    { serial: 'ABC', modelo: 'SM A155M', estado: 'pronto', conectado: true },
    { serial: 'DEF', modelo: null, estado: 'nao_autorizado', conectado: false },
  ]);
  fireEvent.click(botao('Conectar'));
  await screen.findByText('Painel aberto no celular.');
  expect(falsa.conectarUsb).toHaveBeenCalledWith('ABC');
  expect(screen.getByText('Conectado: painel aberto no celular')).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Conectar' })).toBeNull();
  expect(screen.getByRole('button', { name: 'Desconectar' })).toBeTruthy();

  falsa.listarUsb.mockResolvedValue([
    { serial: 'ABC', modelo: 'SM A155M', estado: 'pronto', conectado: false },
    { serial: 'DEF', modelo: null, estado: 'nao_autorizado', conectado: false },
  ]);
  fireEvent.click(botao('Desconectar'));
  await screen.findByText('Cabo liberado.');
  expect(falsa.desconectarUsb).toHaveBeenCalledWith('ABC');
  expect(screen.getByRole('button', { name: 'Conectar' })).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Desconectar' })).toBeNull();
});

it('atualiza lista USB automaticamente ao receber evento usb_alterado', async () => {
  falsa.listarUsb.mockResolvedValue([
    { serial: 'ABC', modelo: 'SM A155M', estado: 'pronto', conectado: true },
  ]);
  await abrirCabo();
  expect(screen.getByText('Conectado: painel aberto no celular')).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Desconectar' })).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Conectar' })).toBeNull();

  falsa.listarUsb.mockResolvedValue([
    { serial: 'ABC', modelo: 'SM A155M', estado: 'pronto', conectado: false },
  ]);
  const aoAlterarUsb = falsa.aoAlterarUsb.mock.calls[0]![0];
  act(() => {
    aoAlterarUsb();
  });
  await screen.findByText('Pronto para conectar');
  expect(screen.getByRole('button', { name: 'Conectar' })).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Desconectar' })).toBeNull();
});

it('desabilita os botões durante a operação e mostra o erro do USB', async () => {
  let falhar: (erro: string) => void = () => undefined;
  falsa.conectarUsb.mockReturnValue(new Promise((_, rejeitar) => (falhar = rejeitar)));
  await abrirCabo();
  fireEvent.click(botao('Conectar'));
  expect(botao('Conectar').disabled).toBe(true);
  expect(botao(WIFI).getAttribute('aria-disabled')).toBe('true');
  fireEvent.click(botao(WIFI));
  expect(falsa.pedirWifi).not.toHaveBeenCalled();
  await act(async () => falhar('Reconecte o cabo.'));
  expect(screen.getByRole('alert').textContent).toBe('Reconecte o cabo.');
  expect(botao('Conectar').disabled).toBe(false);
});

it('mostra a porta ocupada e impede a conexão USB', async () => {
  falsa.estado.mockResolvedValue({
    ...ativo,
    localAtivo: false,
    erroLocal: 'A porta 47800 já está em uso.',
  });
  await abrirCabo();
  expect(screen.getByText('Servidor parado')).toBeTruthy();
  expect(screen.getByRole('alert').textContent).toContain('já está em uso');
  expect(botao('Conectar').disabled).toBe(true);
});

it('atualiza aparelhos pareados quando recebe evento aparelho_pareado do USB', async () => {
  await abrir();
  expect(screen.getByText('Nenhum aparelho pareado.')).toBeTruthy();

  falsa.listarAparelhos.mockResolvedValue([
    {
      aparelhoId: 'ap-usb',
      nome: 'SM A155M',
      criadoEm: 1700000000,
      ultimoUsoEm: 1700000000,
    },
  ]);

  const notificarPareado = falsa.aoParearAparelho.mock.calls[0]![0];
  act(() => {
    notificarPareado();
  });

  await screen.findByText('SM A155M', { selector: 'section[aria-labelledby="titulo-pareados"] strong' });
});

it('lista aparelhos pareados e revoga somente após confirmação', async () => {
  falsa.listarAparelhos.mockResolvedValue([
    {
      aparelhoId: 'ap-1',
      nome: 'Pixel 8',
      criadoEm: 1700000000,
      ultimoUsoEm: 1700000100,
    },
  ]);
  await abrir();
  await screen.findByText('Pixel 8');

  fireEvent.click(botao('Revogar'));
  expect(falsa.revogarAparelho).not.toHaveBeenCalled();

  falsa.listarAparelhos.mockResolvedValue([]);
  fireEvent.click(botao('Confirmar revogação'));
  await screen.findByText('Nenhum aparelho pareado.');
  expect(falsa.revogarAparelho).toHaveBeenCalledWith('ap-1');
});

it('lista os toques mais recentes e cancela todas as escutas ao fechar', async () => {
  const tela = await abrir();
  const tocar = falsa.aoTocar.mock.calls[0]![0];
  act(() => {
    for (let i = 1; i <= 10; i += 1) tocar(`botao-${i}`);
  });
  expect(screen.getByText('botao-10')).toBeTruthy();
  expect(screen.queryByText('botao-2')).toBeNull();
  tela.unmount();
  await act(async () => undefined);
  expect(cancelar).toHaveBeenCalledOnce();
  expect(cancelarPedido).toHaveBeenCalledOnce();
  expect(cancelarEncerramento).toHaveBeenCalledOnce();
  expect(cancelarPareado).toHaveBeenCalledOnce();
  expect(cancelarUsb).toHaveBeenCalledOnce();
  expect(cancelarWifi).toHaveBeenCalledOnce();
  expect(cancelarFalhaTeclado).toHaveBeenCalledOnce();
});

it('exibe aviso não modal para sem_sessao_grafica e portal_negado e esconde ao clicar em Entendi', async () => {
  await abrir();
  expect(screen.queryByTestId('aviso-teclado')).toBeNull();

  const aoFalharTeclado = falsa.aoFalharTeclado.mock.calls[0]![0];
  act(() => {
    aoFalharTeclado('sem_sessao_grafica');
  });

  const avisoSemSessao = screen.getByTestId('aviso-teclado');
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(avisoSemSessao.textContent).toContain('Atalhos de teclado indisponíveis');
  expect(avisoSemSessao.textContent).toContain('terminal da área de trabalho');

  fireEvent.click(botao('Entendi'));
  expect(screen.queryByTestId('aviso-teclado')).toBeNull();

  // Novo evento do mesmo motivo volta a mostrar o aviso.
  act(() => {
    aoFalharTeclado('sem_sessao_grafica');
  });
  expect(screen.getByTestId('aviso-teclado')).toBeTruthy();

  // Outro motivo não exibe aviso; null limpa.
  act(() => {
    aoFalharTeclado('enigo_falhou');
  });
  expect(screen.queryByTestId('aviso-teclado')).toBeNull();

  act(() => {
    aoFalharTeclado('portal_negado');
  });
  expect(screen.getByTestId('aviso-teclado').textContent).toContain(
    'Permissão de teclado negada',
  );
  act(() => {
    aoFalharTeclado(null);
  });
  expect(screen.queryByTestId('aviso-teclado')).toBeNull();
});

it('carrega portal_negado do estado inicial e não reabre após Entendi ao atualizar estado', async () => {
  falsa.estado.mockResolvedValue({
    ...ativo,
    ultimoMotivoFalhaTeclado: 'portal_negado',
  });
  await abrir();

  const aviso = await screen.findByTestId('aviso-teclado');
  expect(aviso.textContent).toContain('Permissão de teclado negada');
  expect(screen.queryByRole('dialog')).toBeNull();

  fireEvent.click(botao('Entendi'));
  expect(screen.queryByTestId('aviso-teclado')).toBeNull();

  // Ação que recarrega api.estado() não deve reabrir o aviso já dispensado.
  fireEvent.click(botao(WIFI));
  await waitFor(() => expect(falsa.estado.mock.calls.length).toBeGreaterThan(2));
  expect(screen.queryByTestId('aviso-teclado')).toBeNull();
});

// ---------------------------------------------------------------------------
// Conectar celular: Wi-Fi
// ---------------------------------------------------------------------------

const PEDIDO = { pedidoId: 'ped-1', nome: '<img src=x onerror=alert(1)>' };
const cartaoWifi = () => screen.getByRole('region', { name: 'Wi-Fi (Android e iPhone)' });
const cartaoUsb = () => screen.getByRole('region', { name: 'Cabo USB (Android)' });
const qr = () => screen.queryByAltText('QR code para pareamento');
/** Avança em passos: o React só aplica as mudanças ao fim de cada `act`. */
const avancar = async (ms: number) => {
  const passo = (duracao: number) => act(() => vi.advanceTimersByTimeAsync(duracao));
  for (let resta = ms; resta > 0; resta -= 500) await passo(Math.min(resta, 500));
  await passo(0);
  await passo(0);
};
const pedirPareamento = () => act(() => falsa.aoPedirPareamento.mock.calls[0]![0](PEDIDO));
const mudarWifi = async (estado: Estado) => {
  falsa.estado.mockResolvedValue(estado);
  await act(async () => falsa.aoAlterarWifi.mock.calls[0]![0]());
  await avancar(0);
};

let visibilidade: DocumentVisibilityState = 'visible';
const mudarVisibilidade = async (valor: DocumentVisibilityState) => {
  visibilidade = valor;
  act(() => {
    document.dispatchEvent(new Event('visibilitychange'));
  });
  await avancar(0);
};

/** Abre com relógio falso, já com as primeiras respostas aplicadas. */
const abrirComRelogio = async (estado: Estado, visivel: DocumentVisibilityState = 'visible') => {
  vi.useFakeTimers();
  visibilidade = visivel;
  vi.spyOn(document, 'visibilityState', 'get').mockImplementation(() => visibilidade);
  falsa.estado.mockResolvedValue(estado);
  const tela = render(<App />);
  await avancar(1);
  return tela;
};
/** Abre, clica no Wi-Fi e recebe `estado` como resultado do pedido. */
const abrirNoWifi = async (estado: Estado, visivel: DocumentVisibilityState = 'visible') => {
  const tela = await abrirComRelogio(ativo, visivel);
  falsa.estado.mockResolvedValue(estado);
  fireEvent.click(botao(WIFI));
  await avancar(1);
  return tela;
};
const abrirNoCabo = async (estado: Estado = ativo) => {
  const tela = await abrirComRelogio(estado);
  fireEvent.click(botao(CABO));
  await avancar(1);
  return tela;
};
const conectado = (total: number): Estado => ({ ...ligado, celularesWifi: total });

it('abre sem escolha: sem QR, sem rede, sem adb e sem convite', async () => {
  await abrirComRelogio(ativo);
  const grupo = screen.getByRole('group', { name: 'Conectar celular' });
  expect(within(grupo).getAllByRole('button')).toHaveLength(2);
  for (const nome of [CABO, WIFI]) {
    expect(botao(nome).getAttribute('aria-pressed')).toBe('false');
  }
  expect(grupo.textContent).toContain('Mais rápido e mais seguro.');
  expect(grupo.textContent).toContain('Sem cabo, na mesma rede.');
  await avancar(60_000);
  expect(screen.queryByRole('region', { name: 'Wi-Fi (Android e iPhone)' })).toBeNull();
  expect(screen.queryByRole('region', { name: 'Cabo USB (Android)' })).toBeNull();
  expect(qr()).toBeNull();
  expect(falsa.pedirWifi).not.toHaveBeenCalled();
  expect(falsa.listarRedes).not.toHaveBeenCalled();
  expect(falsa.listarUsb).not.toHaveBeenCalled();
  expect(falsa.criarConvite).not.toHaveBeenCalled();
});

it('escolher Wi-Fi em rede confiável mostra o QR com um clique só', async () => {
  await abrirNoWifi(ligado);
  expect(falsa.pedirWifi).toHaveBeenCalledOnce();
  expect(falsa.ligarWifi).not.toHaveBeenCalled();
  expect(falsa.listarUsb).not.toHaveBeenCalled();
  expect(botao(WIFI).getAttribute('aria-pressed')).toBe('true');
  expect(qr()).toBeTruthy();
});

it('mostra que está ligando enquanto o pedido não responde', async () => {
  let concluir: () => void = () => undefined;
  await abrirComRelogio(ativo);
  falsa.pedirWifi.mockReturnValueOnce(new Promise((resolver) => (concluir = resolver)));
  fireEvent.click(botao(WIFI));
  await avancar(3_000);
  expect(cartaoWifi().textContent).toContain('Ligando o Wi-Fi…');
  expect(qr()).toBeNull();
  falsa.estado.mockResolvedValue(ligado);
  await act(async () => concluir());
  await avancar(1);
  expect(qr()).toBeTruthy();
});

it.each([
  ['sem_rede', { ...ativo, situacaoWifi: 'sem_rede', redeWifi: null }, 'Nenhuma rede encontrada.'],
  ['erro', { ...ativo, situacaoWifi: 'erro', erroWifi: 'Falhou.' }, 'Falhou.'],
] as const)('%s: explica, tenta de novo e deixa cancelar', async (_nome, estado, texto) => {
  await abrirNoWifi(estado);
  expect(cartaoWifi().textContent).toContain(texto);
  expect(falsa.criarConvite).not.toHaveBeenCalled();
  fireEvent.click(botao('Tentar de novo'));
  await avancar(1);
  expect(falsa.pedirWifi).toHaveBeenCalledTimes(2);

  falsa.estado.mockResolvedValue(ativo);
  fireEvent.click(botao('Cancelar'));
  await avancar(1);
  expect(falsa.desligarWifi).toHaveBeenCalledOnce();
  expect(botao(WIFI).getAttribute('aria-pressed')).toBe('false');
});

it.each([
  ['Confiar e ligar', 'confiar'],
  ['Só desta vez', 'so_desta_vez'],
] as const)('perguntar: %s liga a rede mostrada', async (nome, intencao) => {
  await abrirNoWifi({ ...ativo, situacaoWifi: 'perguntar', redeWifi: cabo });
  const pergunta = screen.getByRole('group', { name: 'Você confia nesta rede?' });
  expect(pergunta.textContent).toContain('Cabo de rede (10.0.0.7)');
  expect(pergunta.textContent).toContain(
    'Confie só na rede da sua casa. A conexão não é criptografada.',
  );
  expect(falsa.ligarWifi).not.toHaveBeenCalled();

  falsa.estado.mockResolvedValue({ ...ligado, redeWifi: cabo });
  fireEvent.click(botao(nome));
  await avancar(1);
  expect(falsa.ligarWifi).toHaveBeenCalledExactlyOnceWith('10.0.0.7', intencao, 2);
  expect(screen.queryByRole('group', { name: 'Você confia nesta rede?' })).toBeNull();
  expect(qr()).toBeTruthy();
});

it('avisa quando não deu para lembrar a rede', async () => {
  await abrirNoWifi({ ...ativo, situacaoWifi: 'perguntar', redeWifi: cabo });
  const aviso = 'Não foi possível lembrar esta rede. O Wi-Fi foi ligado só desta vez.';
  falsa.ligarWifi.mockResolvedValue({ lembrouRede: false, aviso, pergunta: null });
  falsa.estado.mockResolvedValue({ ...ligado, redeWifi: cabo });
  fireEvent.click(botao('Confiar e ligar'));
  await avancar(1);
  expect(screen.getByText(aviso)).toBeTruthy();
  await mudarWifi(ativo);
  expect(screen.queryByText(aviso)).toBeNull();
});


it('escolher Wi-Fi em rede nova pergunta, leva o foco e permite cancelar', async () => {
  await abrirNoWifi({ ...ativo, situacaoWifi: 'perguntar', redeWifi: cabo });
  expect(screen.getByRole('group', { name: 'Você confia nesta rede?' })).toBeTruthy();
  expect(falsa.criarConvite).not.toHaveBeenCalled();
  expect(document.activeElement).toBe(screen.getByText('Você confia nesta rede?'));
  falsa.estado.mockResolvedValue(ativo);
  fireEvent.click(botao('Cancelar'));
  await avancar(1);
  expect(falsa.desligarWifi).toHaveBeenCalledOnce();
  expect(botao(WIFI).getAttribute('aria-pressed')).toBe('false');
  expect(document.activeElement).toBe(botao(WIFI));
});

it('pergunta que aparece sozinha não rouba o foco', async () => {
  await abrirNoWifi(ligado);
  const alvo = botao('Desligar Wi-Fi');
  const fora = botao('Atualizar redes');
  fora.focus();
  await mudarWifi({ ...ativo, situacaoWifi: 'perguntar', redeWifi: cabo });
  expect(alvo.isConnected).toBe(false);
  expect(screen.getByRole('group', { name: 'Você confia nesta rede?' })).toBeTruthy();
  expect(document.activeElement).toBe(fora);
});

it('rede que muda entre a pergunta e a resposta: explica e usa o identificador novo', async () => {
  const trocada = { ...casa, confiavel: false, liberada: false, redeId: 9 };
  await abrirNoWifi({ ...ativo, situacaoWifi: 'perguntar', redeWifi: trocada });
  const aviso = 'A rede mudou desde a pergunta. Confira e responda de novo.';
  const outra = { ...trocada, redeId: 10 };
  falsa.ligarWifi.mockResolvedValueOnce({ lembrouRede: false, aviso, pergunta: outra });
  falsa.estado.mockResolvedValue({ ...ativo, situacaoWifi: 'perguntar', redeWifi: outra });
  fireEvent.click(botao('Confiar e ligar'));
  await avancar(1);
  expect(falsa.ligarWifi).toHaveBeenLastCalledWith('192.168.0.5', 'confiar', 9);
  expect(screen.getByText(aviso)).toBeTruthy();
  falsa.estado.mockResolvedValue({ ...ligado, redeWifi: outra });
  fireEvent.click(botao('Só desta vez'));
  await avancar(1);
  expect(falsa.ligarWifi).toHaveBeenLastCalledWith('192.168.0.5', 'so_desta_vez', 10);
  expect(screen.queryByText(aviso)).toBeNull();
  expect(qr()).toBeTruthy();
});

it('usar outra rede que mudou: pergunta sem esconder que o Wi-Fi atual segue ligado', async () => {
  falsa.listarRedes.mockResolvedValue([casa, { ...cabo, liberada: true }]);
  await abrirNoWifi(ligado);
  falsa.ligarWifi.mockResolvedValueOnce({ lembrouRede: false, aviso: null, pergunta: cabo });
  fireEvent.change(screen.getByLabelText('Escolher outra rede'), { target: { value: cabo.ip } });
  fireEvent.click(botao('Usar esta rede'));
  await avancar(1);
  expect(falsa.ligarWifi).toHaveBeenCalledExactlyOnceWith('10.0.0.7', 'ligar', 2);
  expect(screen.getByRole('group', { name: 'Você confia nesta rede?' }).textContent).toContain(
    '10.0.0.7',
  );
  fireEvent.click(botao('Cancelar'));
  expect(falsa.desligarWifi).not.toHaveBeenCalled();
  expect(qr()).toBeTruthy();
});

it('ligado: mostra QR, orientação e código e volta às opções ao desligar', async () => {
  await abrirNoWifi(ligado);
  expect(falsa.criarConvite).toHaveBeenCalledOnce();
  expect(qr()!.getAttribute('src')).toMatch(/^data:image\/svg\+xml;charset=utf-8,/);
  expect(
    screen.getByText('Aponte a câmera do celular para o QR. Os dois precisam estar na mesma rede.'),
  ).toBeTruthy();
  expect(screen.getByTestId('codigo-pareamento').textContent).toBe('ABCD-EFGH-JKMN');
  expect(screen.getByTestId('contagem-convite').textContent).toBe('Novo QR em 120 s');
  expect(document.querySelector('[style]')).toBeNull();

  falsa.estado.mockResolvedValue(ativo);
  fireEvent.click(botao('Desligar Wi-Fi'));
  await avancar(1);
  expect(falsa.desligarWifi).toHaveBeenCalledOnce();
  expect(qr()).toBeNull();
  // Volta às duas opções, sem botão intermediário.
  expect(botao(WIFI).getAttribute('aria-pressed')).toBe('false');
  expect(document.activeElement).toBe(botao(WIFI));
  expect(screen.queryByRole('region', { name: 'Wi-Fi (Android e iPhone)' })).toBeNull();
  await avancar(300_000);
  expect(falsa.criarConvite).toHaveBeenCalledOnce();
});

it('erro: mostra a mensagem uma vez só e tenta de novo', async () => {
  const erroWifi = 'A porta 47800 já está em uso.';
  await abrirNoWifi({ ...ativo, situacaoWifi: 'erro', erroWifi });
  expect(screen.getByRole('alert').textContent).toBe(erroWifi);

  fireEvent.click(botao('Tentar de novo'));
  await avancar(1);
  expect(falsa.pedirWifi).toHaveBeenCalledTimes(2);
  expect(screen.getAllByRole('alert')).toHaveLength(1);

  // A tarefa de fundo conseguiu depois: o erro some.
  await mudarWifi(ligado);
  expect(screen.queryByRole('alert')).toBeNull();
  expect(qr()).toBeTruthy();
});

it('outras opções: fechado, com endereço, outra rede e esquecer', async () => {
  await abrirNoWifi(ligado);
  const detalhes = screen.getByText('Outras opções').closest('details')!;
  expect(detalhes.open).toBe(false);
  expect(detalhes.textContent).toContain('http://192.168.0.5:47800');
  expect(botao('Usar esta rede').disabled).toBe(true);

  // Outra rede não liberada: o backend devolve a mesma pergunta.
  falsa.ligarWifi.mockResolvedValueOnce({ lembrouRede: false, aviso: null, pergunta: cabo });
  fireEvent.change(screen.getByLabelText('Escolher outra rede'), { target: { value: cabo.ip } });
  fireEvent.click(botao('Usar esta rede'));
  await avancar(1);
  expect(falsa.ligarWifi).toHaveBeenCalledExactlyOnceWith('10.0.0.7', 'ligar', 2);
  fireEvent.click(botao('Só desta vez'));
  await avancar(1);
  expect(falsa.ligarWifi).toHaveBeenLastCalledWith('10.0.0.7', 'so_desta_vez', 2);

  falsa.estado.mockResolvedValue({ ...ativo, redeWifi: { ...casa, confiavel: false, liberada: false } });
  fireEvent.click(botao('Esquecer esta rede'));
  await avancar(1);
  expect(falsa.esquecerRedeWifi).toHaveBeenCalledOnce();
  expect(botao(WIFI).getAttribute('aria-pressed')).toBe('false');
});

it('mostra a falha ao esquecer mesmo com o Wi-Fi já desligado', async () => {
  await abrirNoWifi(ligado);
  falsa.esquecerRedeWifi.mockRejectedValue('Não foi possível esquecer esta rede.');
  falsa.estado.mockResolvedValue(ativo);
  fireEvent.click(botao('Esquecer esta rede'));
  await avancar(1);
  expect(screen.getByRole('alert').textContent).toBe('Não foi possível esquecer esta rede.');
});

it('ignora resposta de estado mais antiga que a última aplicada', async () => {
  await abrirNoWifi(ligado);
  let responderAntiga: (estado: Estado) => void = () => undefined;
  falsa.estado.mockReturnValueOnce(new Promise((resolver) => (responderAntiga = resolver)));
  act(() => falsa.aoAlterarWifi.mock.calls[0]![0]());
  await mudarWifi({ ...ativo, situacaoWifi: 'sem_rede', redeWifi: null });
  expect(qr()).toBeNull();
  await act(async () => responderAntiga(ligado));
  await avancar(1);
  expect(qr()).toBeNull();
  expect(cartaoWifi().textContent).toContain('Nenhuma rede encontrada.');
});

it('aplica a resposta que chegou mesmo se a leitura seguinte travar ou falhar', async () => {
  await abrirNoWifi(ligado);
  let responder: (estado: Estado) => void = () => undefined;
  let falhar: (erro: string) => void = () => undefined;
  falsa.estado
    .mockReturnValueOnce(new Promise((resolver) => (responder = resolver)))
    .mockReturnValueOnce(new Promise((_, rejeitar) => (falhar = rejeitar)));
  const avisar = falsa.aoAlterarWifi.mock.calls[0]![0];
  act(() => avisar());
  act(() => avisar());
  await act(async () => responder({ ...ativo, situacaoWifi: 'sem_rede', redeWifi: null }));
  expect(qr()).toBeNull();
  await act(async () => falhar('Falhou.'));
  expect(qr()).toBeNull();
});

it.each(['sem_rede', 'perguntar', 'desligado', 'erro'] as const)(
  'nunca mostra nem cria QR em %s, mesmo com endereço no estado',
  async (situacaoWifi) => {
    await abrirNoWifi({ ...ligado, situacaoWifi });
    await avancar(20_000);
    expect(qr()).toBeNull();
    expect(falsa.criarConvite).not.toHaveBeenCalled();
  },
);

it('assina os eventos antes da primeira leitura do estado', async () => {
  let assinado: (cancelar: () => void) => void = () => undefined;
  falsa.aoAlterarWifi.mockReturnValue(new Promise((resolver) => (assinado = resolver)));
  await abrirComRelogio(ativo);
  await mudarVisibilidade('hidden');
  await mudarVisibilidade('visible');
  expect(falsa.estado).not.toHaveBeenCalled();
  await act(async () => assinado(cancelarWifi));
  expect(falsa.estado).toHaveBeenCalledOnce();
});

it('relê o estado quando a janela volta a ficar visível', async () => {
  await abrirNoWifi(ligado);
  await mudarVisibilidade('hidden');
  // O Wi-Fi caiu e o aviso se perdeu.
  falsa.estado.mockResolvedValue({ ...ativo, situacaoWifi: 'sem_rede', redeWifi: null });
  const antes = falsa.estado.mock.calls.length;
  await avancar(1_000);
  expect(falsa.estado).toHaveBeenCalledTimes(antes);
  await mudarVisibilidade('visible');
  expect(qr()).toBeNull();
  const convites = falsa.criarConvite.mock.calls.length;
  await avancar(300_000);
  expect(falsa.criarConvite).toHaveBeenCalledTimes(convites);
});

// ---------------------------------------------------------------------------
// Celulares conectados e troca entre cabo e Wi-Fi
// ---------------------------------------------------------------------------

it('conectar esconde o QR, cancela o convite e para a renovação', async () => {
  await abrirNoWifi(ligado);
  await mudarWifi(conectado(1));
  expect(qr()).toBeNull();
  expect(screen.getByText('1 celular conectado pelo Wi-Fi')).toBeTruthy();
  expect(falsa.cancelarConvite).toHaveBeenCalledOnce();
  await avancar(300_000);
  expect(falsa.criarConvite).toHaveBeenCalledOnce();
  await mudarWifi(conectado(3));
  expect(screen.getByText('3 celulares conectados pelo Wi-Fi')).toBeTruthy();

  // Ligado e sem celular: o QR volta.
  await mudarWifi(ligado);
  await avancar(1);
  expect(qr()).toBeTruthy();
});

it('depois de Permitir, o QR não pisca antes de o celular entrar', async () => {
  await abrirNoWifi(ligado);
  pedirPareamento();
  fireEvent.click(botao('Permitir'));
  await avancar(500);
  expect(qr()).toBeNull();
  await mudarWifi(conectado(1));
  await avancar(60_000);
  expect(falsa.criarConvite).toHaveBeenCalledOnce();
  // O convite já tinha virado pedido; cancelar de novo recusaria outro pedido.
  expect(falsa.cancelarConvite).not.toHaveBeenCalled();
});

it('pedido que chega junto com a conexão de outro celular não é recusado', async () => {
  await abrirNoWifi(ligado);
  falsa.estado.mockResolvedValue(conectado(1));
  // Os dois avisos entram na mesma atualização da tela.
  await act(async () => {
    falsa.aoAlterarWifi.mock.calls[0]![0]();
    falsa.aoPedirPareamento.mock.calls[0]![0](PEDIDO);
  });
  await avancar(1);
  expect(screen.getByText('1 celular conectado pelo Wi-Fi')).toBeTruthy();
  expect(screen.getByRole('dialog')).toBeTruthy();
  expect(falsa.cancelarConvite).not.toHaveBeenCalled();
});

it('trocar de opção fecha Conectar outro celular', async () => {
  await abrirNoWifi(conectado(1));
  fireEvent.click(botao('Conectar outro celular'));
  await avancar(1);
  expect(qr()).toBeTruthy();
  for (const opcao of [CABO, WIFI]) {
    fireEvent.click(botao(opcao));
    await avancar(1);
  }
  expect(qr()).toBeNull();
  expect(botao('Conectar outro celular')).toBeTruthy();
  expect(falsa.criarConvite).toHaveBeenCalledOnce();
});

it('Conectar outro celular mostra o QR até alguém entrar ou Esconder QR', async () => {
  await abrirNoWifi(conectado(1));
  expect(falsa.criarConvite).not.toHaveBeenCalled();
  fireEvent.click(botao('Conectar outro celular'));
  await avancar(1);
  expect(qr()).toBeTruthy();
  await avancar(121_500);
  expect(falsa.criarConvite).toHaveBeenCalledTimes(2);

  fireEvent.click(botao('Esconder QR'));
  await avancar(200_000);
  expect(qr()).toBeNull();
  expect(falsa.cancelarConvite).toHaveBeenCalledTimes(1);
  expect(falsa.criarConvite).toHaveBeenCalledTimes(2);

  fireEvent.click(botao('Conectar outro celular'));
  await avancar(1);
  expect(qr()).toBeTruthy();
  await mudarWifi(conectado(2));
  expect(qr()).toBeNull();
  expect(botao('Conectar outro celular')).toBeTruthy();
  expect(falsa.cancelarConvite).toHaveBeenCalledTimes(2);

  // Alguém sair não reabre o QR.
  await mudarWifi(conectado(1));
  await avancar(1);
  expect(qr()).toBeNull();
});

it('cancelamento em andamento nunca mata o convite seguinte', async () => {
  await abrirNoWifi(conectado(1));
  fireEvent.click(botao('Conectar outro celular'));
  await avancar(1);
  let concluir: () => void = () => undefined;
  falsa.cancelarConvite.mockReturnValueOnce(new Promise((resolver) => (concluir = resolver)));
  fireEvent.click(botao('Esconder QR'));
  fireEvent.click(botao('Conectar outro celular'));
  await avancar(1_000);
  expect(falsa.criarConvite).toHaveBeenCalledTimes(1);
  await act(async () => concluir());
  await avancar(1);
  expect(falsa.criarConvite).toHaveBeenCalledTimes(2);
  expect(qr()).toBeTruthy();
});

it('convite que nasce depois de o QR sair da tela é cancelado', async () => {
  let entregar: () => void = () => undefined;
  falsa.criarConvite.mockReturnValueOnce(
    new Promise(
      (resolver) =>
        (entregar = () =>
          resolver({ url: 'x', codigo: 'VELH-OVEL-HOVE', qrSvg: '<svg/>', validadeSegundos: 120 })),
    ),
  );
  await abrirNoWifi(ligado);
  await mudarWifi(conectado(1));
  expect(falsa.cancelarConvite).not.toHaveBeenCalled();
  await act(async () => entregar());
  await avancar(1);
  expect(falsa.cancelarConvite).toHaveBeenCalledOnce();
  expect(qr()).toBeNull();
});

it('Wi-Fi para cabo sem celular: desliga o Wi-Fi', async () => {
  await abrirNoWifi(ligado);
  falsa.estado.mockResolvedValue(ativo);
  fireEvent.click(botao(CABO));
  await avancar(1);
  expect(falsa.desligarWifi).toHaveBeenCalledOnce();
  expect(qr()).toBeNull();
  expect(cartaoUsb().textContent).toContain('SM A155M');
  expect(screen.queryByText(/Wi-Fi ligado/)).toBeNull();

  // E de volta: pede de novo.
  falsa.estado.mockResolvedValue(ligado);
  fireEvent.click(botao(WIFI));
  await avancar(1);
  expect(falsa.pedirWifi).toHaveBeenCalledTimes(2);
  expect(qr()).toBeTruthy();
});

it('Wi-Fi para cabo com celular conectado: mantém ligado, sem QR e com Desligar', async () => {
  await abrirNoWifi(conectado(1));
  fireEvent.click(botao('Conectar outro celular'));
  await avancar(1);
  fireEvent.click(botao(CABO));
  await avancar(1);
  expect(falsa.desligarWifi).not.toHaveBeenCalled();
  expect(falsa.cancelarConvite).toHaveBeenCalledOnce();
  expect(qr()).toBeNull();
  expect(screen.getByText('Wi-Fi ligado: 1 celular conectado')).toBeTruthy();
  await mudarWifi(conectado(2));
  expect(screen.getByText('Wi-Fi ligado: 2 celulares conectados')).toBeTruthy();
  await mudarWifi(ligado);
  await avancar(200_000);
  expect(screen.getByText('Wi-Fi ligado: nenhum celular conectado')).toBeTruthy();
  expect(falsa.criarConvite).toHaveBeenCalledOnce();

  falsa.estado.mockResolvedValue(ativo);
  fireEvent.click(botao('Desligar Wi-Fi'));
  await avancar(1);
  expect(falsa.desligarWifi).toHaveBeenCalledOnce();
  expect(screen.queryByText(/Wi-Fi ligado/)).toBeNull();
  expect(cartaoUsb()).toBeTruthy();
});

it('Wi-Fi para cabo com pedido aguardando Permitir: não derruba o pedido', async () => {
  await abrirNoWifi(ligado);
  pedirPareamento();
  fireEvent.click(botao(CABO));
  await avancar(1);
  expect(falsa.desligarWifi).not.toHaveBeenCalled();
  expect(falsa.cancelarConvite).not.toHaveBeenCalled();
  fireEvent.click(botao('Permitir'));
  await avancar(1);
  expect(falsa.responderPareamento).toHaveBeenCalledExactlyOnceWith('ped-1', true);
  expect(falsa.criarConvite).toHaveBeenCalledOnce();
});

it('cabo para Wi-Fi: mantém o USB e mostra o nome com Desconectar', async () => {
  const noCabo: Aparelho = { serial: 'ABC', modelo: 'SM A155M', estado: 'pronto', conectado: true };
  falsa.listarUsb.mockResolvedValue([noCabo]);
  await abrirNoCabo();
  expect(screen.queryByText('Cabo: SM A155M conectado')).toBeNull();
  falsa.estado.mockResolvedValue(ligado);
  fireEvent.click(botao(WIFI));
  await avancar(1);
  expect(falsa.desconectarUsb).not.toHaveBeenCalled();
  expect(screen.getByText('Cabo: SM A155M conectado')).toBeTruthy();
  expect(qr()).toBeTruthy();

  // Com celular no cabo a lista continua viva; sem ele, o adb para de ser consultado.
  const antes = falsa.listarUsb.mock.calls.length;
  await avancar(3_100);
  expect(falsa.listarUsb.mock.calls.length).toBe(antes + 1);
  falsa.listarUsb.mockResolvedValue([{ ...noCabo, conectado: false }]);
  fireEvent.click(botao('Desconectar'));
  await avancar(1);
  expect(falsa.desconectarUsb).toHaveBeenCalledExactlyOnceWith('ABC');
  expect(screen.queryByText('Cabo: SM A155M conectado')).toBeNull();
  const depois = falsa.listarUsb.mock.calls.length;
  act(() => falsa.aoAlterarUsb.mock.calls[0]![0]());
  await avancar(60_000);
  expect(falsa.listarUsb.mock.calls.length).toBe(depois);
});

it('mostra a falha ao desconectar o cabo pela linha do Wi-Fi', async () => {
  falsa.listarUsb.mockResolvedValue([
    { serial: 'ABC', modelo: null, estado: 'pronto', conectado: true },
  ]);
  await abrirNoCabo();
  falsa.estado.mockResolvedValue(ligado);
  fireEvent.click(botao(WIFI));
  await avancar(1);
  falsa.desconectarUsb.mockRejectedValue('Retire o cabo para garantir.');
  falsa.listarUsb.mockResolvedValue([]);
  fireEvent.click(botao('Desconectar'));
  await avancar(1);
  expect(screen.getByRole('alert').textContent).toBe('Retire o cabo para garantir.');
  expect(screen.queryByText('Cabo: ABC conectado')).toBeNull();
});

// ---------------------------------------------------------------------------
// QR automático
// ---------------------------------------------------------------------------

it('renova o QR ao expirar, um convite por vez', async () => {
  await abrirNoWifi(ligado);
  await avancar(118_000);
  expect(falsa.criarConvite).toHaveBeenCalledTimes(1);
  await avancar(4_000);
  expect(falsa.criarConvite).toHaveBeenCalledTimes(2);
  expect(qr()).toBeTruthy();

  // Criação lenta: nada de segundo convite em paralelo, nem ao esconder e mostrar a janela.
  let entregar: () => void = () => undefined;
  const convite = await falsa.criarConvite.mock.results[0]!.value;
  falsa.criarConvite.mockReturnValueOnce(
    new Promise((resolver) => (entregar = () => resolver(convite))),
  );
  await avancar(122_000);
  expect(falsa.criarConvite).toHaveBeenCalledTimes(3);
  await mudarVisibilidade('hidden');
  await mudarVisibilidade('visible');
  await avancar(60_000);
  expect(falsa.criarConvite).toHaveBeenCalledTimes(3);
  await act(async () => entregar());
  expect(qr()).toBeTruthy();
});

it('troca o QR quando o convite morre com o mesmo endereço e a mesma situação', async () => {
  await abrirNoWifi(ligado);
  falsa.criarConvite.mockResolvedValue({
    url: 'http://192.168.0.5:47800/#p=novo',
    codigo: 'NOVO-NOVO-NOVO',
    qrSvg: '<svg/>',
    validadeSegundos: 120,
  });
  await mudarWifi(ligado);
  expect(falsa.criarConvite).toHaveBeenCalledTimes(1);
  await mudarWifi({ ...ligado, versaoConvite: 2 });
  await avancar(1);
  expect(falsa.criarConvite).toHaveBeenCalledTimes(2);
  expect(screen.getByTestId('codigo-pareamento').textContent).toBe('NOVO-NOVO-NOVO');
});

it('não renova com pedido aguardando Permitir e renova depois da resposta', async () => {
  await abrirNoWifi(ligado);
  pedirPareamento();
  expect(qr()).toBeNull();
  const dialogo = screen.getByRole('dialog');
  expect(dialogo.textContent).toContain("Permitir o aparelho '<img src=x onerror=alert(1)>'?");
  expect(dialogo.querySelector('img')).toBeNull();

  await avancar(300_000);
  await mudarVisibilidade('hidden');
  await mudarVisibilidade('visible');
  await mudarWifi(ligado);
  await avancar(60_000);
  expect(falsa.criarConvite).toHaveBeenCalledTimes(1);

  // A resposta ainda em andamento também não pode cancelar o pedido.
  let concluir: () => void = () => undefined;
  falsa.responderPareamento.mockReturnValueOnce(
    new Promise((resolver) => (concluir = () => resolver(null))),
  );
  fireEvent.click(botao('Permitir'));
  await avancar(5_000);
  expect(falsa.responderPareamento).toHaveBeenCalledExactlyOnceWith('ped-1', true);
  expect(falsa.criarConvite).toHaveBeenCalledTimes(1);
  await act(async () => concluir());
  await avancar(2_000);
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(falsa.criarConvite).toHaveBeenCalledTimes(2);
  expect(qr()).toBeTruthy();
});

it('renova depois de Recusar e quando o pedido se encerra sozinho', async () => {
  await abrirNoWifi(ligado);
  pedirPareamento();
  fireEvent.click(botao('Recusar'));
  await avancar(2_000);
  expect(falsa.responderPareamento).toHaveBeenCalledExactlyOnceWith('ped-1', false);
  expect(falsa.criarConvite).toHaveBeenCalledTimes(2);

  pedirPareamento();
  act(() => falsa.aoEncerrarPedidoPareamento.mock.calls[0]![0]('ped-1'));
  await avancar(2_000);
  expect(falsa.criarConvite).toHaveBeenCalledTimes(3);
});

it('com a janela oculta deixa o convite expirar e cria outro ao voltar', async () => {
  await abrirNoWifi(ligado);
  await mudarVisibilidade('hidden');
  await avancar(600_000);
  expect(falsa.criarConvite).toHaveBeenCalledTimes(1);
  expect(qr()).toBeNull();
  await mudarVisibilidade('visible');
  expect(falsa.criarConvite).toHaveBeenCalledTimes(2);
});

it('nem cria convite nem procura celular se abrir com a janela oculta', async () => {
  await abrirNoWifi(ligado, 'hidden');
  await avancar(60_000);
  expect(falsa.criarConvite).not.toHaveBeenCalled();
  expect(falsa.listarUsb).not.toHaveBeenCalled();
});

it('erro ao criar convite espera 15 s antes de tentar de novo', async () => {
  falsa.criarConvite.mockRejectedValue('Não foi possível criar o convite.');
  await abrirNoWifi(ligado);
  expect(screen.getByRole('alert').textContent).toContain('Não foi possível criar o convite.');
  await mudarVisibilidade('hidden');
  await mudarVisibilidade('visible');
  await avancar(14_900);
  expect(falsa.criarConvite).toHaveBeenCalledTimes(1);
  await avancar(200);
  expect(falsa.criarConvite).toHaveBeenCalledTimes(2);
  await avancar(14_000);
  expect(falsa.criarConvite).toHaveBeenCalledTimes(2);
});

it('descarta convite que chega depois de o Wi-Fi desligar', async () => {
  let entregar: () => void = () => undefined;
  falsa.criarConvite.mockReturnValueOnce(
    new Promise(
      (resolver) =>
        (entregar = () =>
          resolver({ url: 'x', codigo: 'VELH-OVEL-HOVE', qrSvg: '<svg/>', validadeSegundos: 120 })),
    ),
  );
  await abrirNoWifi(ligado);
  await mudarWifi(ativo);
  await mudarWifi(ligado);
  await act(async () => entregar());
  await avancar(1);
  expect(screen.queryByText('VELH-OVEL-HOVE')).toBeNull();
  expect(screen.getByTestId('codigo-pareamento').textContent).toBe('ABCD-EFGH-JKMN');
});

// ---------------------------------------------------------------------------
// Lista USB automática
// ---------------------------------------------------------------------------

it('mostra o celular plugado sem clique, sem sobrepor chamadas nem travar botões', async () => {
  falsa.listarUsb.mockResolvedValue([]);
  await abrirNoCabo();
  expect(cartaoUsb().textContent).toContain(
    'Nenhum celular encontrado. Conecte o cabo e ative a Depuração USB.',
  );
  expect(screen.queryByRole('button', { name: 'Procurar celulares' })).toBeNull();

  const celular: Aparelho = {
    serial: 'ABC',
    modelo: 'SM A155M',
    estado: 'pronto',
    conectado: false,
  };
  let entregar: () => void = () => undefined;
  falsa.listarUsb.mockReturnValueOnce(
    new Promise((resolver) => (entregar = () => resolver([celular]))),
  );
  await avancar(3_000);
  expect(falsa.listarUsb).toHaveBeenCalledTimes(2);
  expect(botao(WIFI).getAttribute('aria-disabled')).toBe('false');
  await avancar(30_000);
  await mudarVisibilidade('hidden');
  await mudarVisibilidade('visible');
  expect(falsa.listarUsb).toHaveBeenCalledTimes(2);
  await act(async () => entregar());
  expect(screen.getByText('SM A155M')).toBeTruthy();
  expect(botao('Conectar').disabled).toBe(false);
  expect(falsa.conectarUsb).not.toHaveBeenCalled();
});

it('atualizar a lista não apaga o aviso da última ação e para com a janela oculta', async () => {
  await abrirNoCabo();
  fireEvent.click(botao('Conectar'));
  await avancar(1);
  expect(screen.getByText('Painel aberto no celular.')).toBeTruthy();
  const antes = falsa.listarUsb.mock.calls.length;
  await avancar(9_100);
  expect(falsa.listarUsb.mock.calls.length).toBe(antes + 3);
  expect(screen.getByText('Painel aberto no celular.')).toBeTruthy();

  await mudarVisibilidade('hidden');
  await avancar(60_000);
  expect(falsa.listarUsb.mock.calls.length).toBe(antes + 3);
});

it('erro do adb não pisca e tenta de novo a cada 15 s', async () => {
  falsa.listarUsb.mockRejectedValue('adb não encontrado.');
  await abrirNoCabo();
  const alerta = screen.getByRole('alert');
  const mudancas: MutationRecord[] = [];
  const observador = new MutationObserver((registros) => mudancas.push(...registros));
  observador.observe(cartaoUsb(), { childList: true, characterData: true, subtree: true });

  await avancar(14_900);
  expect(falsa.listarUsb).toHaveBeenCalledTimes(1);
  await avancar(200);
  expect(falsa.listarUsb).toHaveBeenCalledTimes(2);
  await avancar(15_000);
  expect(falsa.listarUsb).toHaveBeenCalledTimes(3);
  expect(screen.getByRole('alert')).toBe(alerta);
  expect(mudancas).toHaveLength(0);
  observador.disconnect();

  falsa.listarUsb.mockResolvedValue([]);
  await avancar(15_000);
  expect(screen.queryByRole('alert')).toBeNull();
});

it('limpa todos os temporizadores ao desmontar', async () => {
  const tela = await abrirNoWifi(ligado);
  expect(vi.getTimerCount()).toBeGreaterThan(0);
  tela.unmount();
  await avancar(0);
  expect(vi.getTimerCount()).toBe(0);
  const chamadas = falsa.listarUsb.mock.calls.length + falsa.criarConvite.mock.calls.length;
  await avancar(300_000);
  expect(falsa.listarUsb.mock.calls.length + falsa.criarConvite.mock.calls.length).toBe(chamadas);
});
