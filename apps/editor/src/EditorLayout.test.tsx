import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { api, type ConfigLayout } from './api';
import { EditorLayout } from './EditorLayout';

vi.mock('./api', () => ({
  api: {
    obterLayout: vi.fn(),
    salvarLayout: vi.fn(),
    testarBotao: vi.fn(),
  },
}));

const falsa = vi.mocked(api);

function layoutBase(): ConfigLayout {
  return {
    grade: { linhas: 2, colunas: 3 },
    paginas: [
      {
        id: 'principal',
        nome: 'Principal',
        botoes: [
          {
            id: 'btn-1',
            linha: 0,
            coluna: 0,
            rotulo: 'Docs',
            cor: '#0ea5e9',
            acao: { tipo: 'site', url: 'https://example.com' },
          },
        ],
      },
    ],
  };
}

describe('EditorLayout', () => {
  beforeEach(() => {
    vi.resetAllMocks();
    let memoria = layoutBase();
    falsa.obterLayout.mockImplementation(async () => structuredClone(memoria));
    falsa.salvarLayout.mockImplementation(async (novo) => {
      let seq = 10;
      const salvo: ConfigLayout = {
        ...novo,
        paginas: novo.paginas.map((p) => ({
          ...p,
          id: p.id || `pag-${seq++}`,
          botoes: p.botoes.map((b) => ({
            ...b,
            id: b.id || `btn-${seq++}`,
          })),
        })),
      };
      memoria = structuredClone(salvo);
      return salvo;
    });
    falsa.testarBotao.mockResolvedValue(undefined);
  });

  afterEach(() => {
    cleanup();
  });

  it('cria botão de programa com argumentos separados em linhas, edita, testa e remove', async () => {
    render(<EditorLayout />);
    await screen.findByRole('button', { name: /Botão Docs/i });

    // Clicar em célula vazia (linha 1, coluna 2) para criar novo botão.
    fireEvent.click(screen.getByRole('button', { name: 'Célula vazia linha 1, coluna 2' }));
    fireEvent.change(screen.getByLabelText('Rótulo'), { target: { value: 'Terminal' } });
    fireEvent.change(screen.getByLabelText('Cor'), { target: { value: '#22c55e' } });
    fireEvent.change(screen.getByLabelText('Tipo de ação'), { target: { value: 'programa' } });
    fireEvent.change(screen.getByLabelText('Caminho do programa'), {
      target: { value: '/usr/bin/gnome-terminal' },
    });
    fireEvent.change(screen.getByLabelText('Argumentos (um por linha)'), {
      target: { value: '--working-directory\n/tmp' },
    });

    fireEvent.click(screen.getByRole('button', { name: 'Salvar' }));
    await screen.findByText('Botão salvo.');

    expect(falsa.salvarLayout).toHaveBeenCalledWith({
      grade: { linhas: 2, colunas: 3 },
      paginas: [
        {
          id: 'principal',
          nome: 'Principal',
          botoes: [
            expect.objectContaining({ id: 'btn-1', rotulo: 'Docs' }),
            {
              id: '',
              linha: 0,
              coluna: 1,
              rotulo: 'Terminal',
              cor: '#22c55e',
              acao: {
                tipo: 'programa',
                caminho: '/usr/bin/gnome-terminal',
                argumentos: ['--working-directory', '/tmp'],
              },
            },
          ],
        },
      ],
    });

    // Testar botão recém-salvo.
    fireEvent.click(screen.getByRole('button', { name: 'Testar' }));
    await screen.findByText('Ação executada no PC.');
    expect(falsa.testarBotao).toHaveBeenCalledWith('btn-10');

    // Editar botão existente para pasta.
    fireEvent.click(screen.getByRole('button', { name: /Botão Docs/i }));
    fireEvent.change(screen.getByLabelText('Rótulo'), { target: { value: 'Home' } });
    fireEvent.change(screen.getByLabelText('Tipo de ação'), { target: { value: 'pasta' } });
    fireEvent.change(screen.getByLabelText('Caminho da pasta'), {
      target: { value: '/home/fabio' },
    });
    fireEvent.click(screen.getByRole('button', { name: 'Salvar' }));
    await screen.findByRole('button', { name: /Botão Home/i });

    // Remover botão.
    fireEvent.click(screen.getByRole('button', { name: 'Remover' }));
    await screen.findByText('Botão removido.');
    expect(screen.queryByRole('button', { name: /Botão Home/i })).toBeNull();
  });

  it('cria, renomeia e apaga página somente após confirmação', async () => {
    render(<EditorLayout />);
    await screen.findByRole('tab', { name: 'Principal' });

    const botaoApagar = screen.getByRole<HTMLButtonElement>('button', { name: 'Apagar página' });
    expect(botaoApagar.disabled).toBe(true);

    // Criar nova página.
    fireEvent.click(screen.getByRole('button', { name: 'Nova página' }));
    fireEvent.change(screen.getByLabelText('Nome da página'), { target: { value: 'Mídia' } });
    fireEvent.click(screen.getByRole('button', { name: 'Criar página' }));

    const abaMidia = await screen.findByRole('tab', { name: 'Mídia' });
    expect(abaMidia.getAttribute('aria-selected')).toBe('true');
    expect(botaoApagar.disabled).toBe(false);

    // Renomear página.
    fireEvent.click(screen.getByRole('button', { name: 'Renomear página' }));
    fireEvent.change(screen.getByLabelText('Novo nome da página'), {
      target: { value: 'Atalhos' },
    });
    fireEvent.click(screen.getByRole('button', { name: 'Salvar nome' }));
    await screen.findByRole('tab', { name: 'Atalhos' });

    // Apagar exige confirmação.
    const chamadasAntes = falsa.salvarLayout.mock.calls.length;
    fireEvent.click(screen.getByRole('button', { name: 'Apagar página' }));
    expect(screen.getByText("Apagar a página 'Atalhos'?")).toBeTruthy();
    expect(falsa.salvarLayout).toHaveBeenCalledTimes(chamadasAntes);

    fireEvent.click(screen.getByRole('button', { name: 'Confirmar exclusão' }));
    await screen.findByRole('tab', { name: 'Principal' });
    expect(screen.queryByRole('tab', { name: 'Atalhos' })).toBeNull();
  });

  it('exibe erros de validação no campo certo sem chamar salvarLayout', async () => {
    render(<EditorLayout />);
    await screen.findByRole('button', { name: /Botão Docs/i });

    fireEvent.click(screen.getByRole('button', { name: 'Célula vazia linha 1, coluna 2' }));
    fireEvent.change(screen.getByLabelText('Rótulo'), { target: { value: '   ' } });
    fireEvent.change(screen.getByLabelText('Cor'), { target: { value: 'azul' } });
    fireEvent.change(screen.getByLabelText('URL do site'), {
      target: { value: 'javascript:alert(1)' },
    });
    fireEvent.click(screen.getByRole('button', { name: 'Salvar' }));

    expect(screen.getByText(/rótulo deve ter de 1 a 24/)).toBeTruthy();
    expect(screen.getByText(/cor válida no formato #rrggbb/)).toBeTruthy();
    expect(screen.getByText(/Apenas endereços http:\/\/ ou https:\/\//)).toBeTruthy();
    expect(falsa.salvarLayout).not.toHaveBeenCalled();

    // Caminho relativo e >32 argumentos no tipo programa.
    fireEvent.change(screen.getByLabelText('Rótulo'), { target: { value: 'App' } });
    fireEvent.change(screen.getByLabelText('Cor'), { target: { value: '#0ea5e9' } });
    fireEvent.change(screen.getByLabelText('Tipo de ação'), { target: { value: 'programa' } });
    fireEvent.change(screen.getByLabelText('Caminho do programa'), {
      target: { value: 'relativo/bin' },
    });
    fireEvent.change(screen.getByLabelText('Argumentos (um por linha)'), {
      target: { value: Array.from({ length: 33 }, (_, i) => `--a${i}`).join('\n') },
    });
    fireEvent.click(screen.getByRole('button', { name: 'Salvar' }));

    expect(screen.getByText(/caminho absoluto do programa/)).toBeTruthy();
    expect(screen.getByText(/no máximo 32 argumentos/)).toBeTruthy();
    expect(falsa.salvarLayout).not.toHaveBeenCalled();

    // Erro estruturado devolvido pelo backend vai para o campo certo.
    falsa.salvarLayout.mockRejectedValueOnce({
      campo: 'caminho',
      mensagem: 'Caminho recusado no servidor.',
    });
    fireEvent.change(screen.getByLabelText('Caminho do programa'), {
      target: { value: '/usr/bin/env' },
    });
    fireEvent.change(screen.getByLabelText('Argumentos (um por linha)'), { target: { value: '' } });
    fireEvent.click(screen.getByRole('button', { name: 'Salvar' }));
    await screen.findByText('Caminho recusado no servidor.');
  });
});
