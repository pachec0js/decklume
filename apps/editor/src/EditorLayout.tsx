import { useEffect, useRef, useState, type FormEvent } from 'react';
import {
  api,
  type BotaoConfig,
  type ConfigLayout,
  type Grade,
  type ModificadorTecla,
  type TeclaAtalho,
} from './api';
import { ModalAtalho } from './ModalAtalho';
import {
  corTextoContraste,
  formatarAtalho,
  MAX_COLUNAS,
  MAX_LINHAS,
  MAX_PAGINAS,
  MIN_COLUNAS,
  MIN_LINHAS,
  ordenarModificadores,
  parsearErroComandoLayout,
  validarFormularioBotao,
  validarNomePagina,
  validarRedimensionamentoGrade,
  type ErrosFormularioBotao,
  type RascunhoBotao,
  type TipoAcao,
} from './validacaoLayout';

interface CelulaSelecionada {
  linha: number;
  coluna: number;
}

interface EditorLayoutProps {
  ehWayland?: boolean;
}

function rascunhoVazio(): RascunhoBotao {
  return {
    rotulo: '',
    cor: '#0ea5e9',
    tipo: 'site',
    caminho: '',
    argumentosTexto: '',
    url: '',
    modificadores: [],
    tecla: null,
  };
}

function rascunhoDeBotao(botao: BotaoConfig): RascunhoBotao {
  switch (botao.acao.tipo) {
    case 'programa':
      return {
        rotulo: botao.rotulo,
        cor: botao.cor,
        tipo: 'programa',
        caminho: botao.acao.caminho,
        argumentosTexto: botao.acao.argumentos.join('\n'),
        url: '',
        modificadores: [],
        tecla: null,
      };
    case 'site':
      return {
        rotulo: botao.rotulo,
        cor: botao.cor,
        tipo: 'site',
        caminho: '',
        argumentosTexto: '',
        url: botao.acao.url,
        modificadores: [],
        tecla: null,
      };
    case 'pasta':
      return {
        rotulo: botao.rotulo,
        cor: botao.cor,
        tipo: 'pasta',
        caminho: botao.acao.caminho,
        argumentosTexto: '',
        url: '',
        modificadores: [],
        tecla: null,
      };
    case 'atalho':
      return {
        rotulo: botao.rotulo,
        cor: botao.cor,
        tipo: 'atalho',
        caminho: '',
        argumentosTexto: '',
        url: '',
        modificadores: ordenarModificadores(botao.acao.modificadores),
        tecla: botao.acao.tecla,
      };
  }
}

function rascunhoIgualAoBotao(rascunho: RascunhoBotao, botao: BotaoConfig | null): boolean {
  if (botao === null) return false;
  const original = rascunhoDeBotao(botao);
  const modsRascunho = ordenarModificadores(rascunho.modificadores);
  const modsOriginal = ordenarModificadores(original.modificadores);
  const mesmosMods =
    modsRascunho.length === modsOriginal.length &&
    modsRascunho.every((mod, idx) => mod === modsOriginal[idx]);
  return (
    rascunho.rotulo === original.rotulo &&
    rascunho.cor === original.cor &&
    rascunho.tipo === original.tipo &&
    rascunho.caminho === original.caminho &&
    rascunho.argumentosTexto === original.argumentosTexto &&
    rascunho.url === original.url &&
    rascunho.tecla === original.tecla &&
    mesmosMods
  );
}

export function EditorLayout({ ehWayland = false }: EditorLayoutProps) {
  const botaoDefinirAtalhoRef = useRef<HTMLButtonElement | null>(null);
  const [modalAtalhoAberta, setModalAtalhoAberta] = useState(false);
  const [layout, setLayout] = useState<ConfigLayout | null>(null);
  const [paginaAtivaId, setPaginaAtivaId] = useState<string>('');
  const [celulaSelecionada, setCelulaSelecionada] = useState<CelulaSelecionada | null>(null);
  const [rascunho, setRascunho] = useState<RascunhoBotao>(() => rascunhoVazio());
  const [errosCampo, setErrosCampo] = useState<ErrosFormularioBotao>({});
  const [erroGeral, setErroGeral] = useState<string | null>(null);
  const [erroGrade, setErroGrade] = useState<string | null>(null);
  const [avisoAcao, setAvisoAcao] = useState<string | null>(null);
  const [ocupado, setOcupado] = useState(false);

  const [criandoPagina, setCriandoPagina] = useState(false);
  const [nomeNovaPagina, setNomeNovaPagina] = useState('');
  const [erroNovaPagina, setErroNovaPagina] = useState<string | null>(null);

  const [renomeandoPagina, setRenomeandoPagina] = useState(false);
  const [nomeRenomearPagina, setNomeRenomearPagina] = useState('');
  const [erroRenomearPagina, setErroRenomearPagina] = useState<string | null>(null);

  const [confirmandoExclusaoPagina, setConfirmandoExclusaoPagina] = useState(false);

  useEffect(() => {
    let ativo = true;
    api.obterLayout().then(
      (carregado) => {
        if (!ativo) return;
        setLayout(carregado);
        setPaginaAtivaId(carregado.paginas[0]?.id ?? '');
      },
      (erro: unknown) => {
        if (!ativo) return;
        setErroGeral(parsearErroComandoLayout(erro).mensagem);
      },
    );
    return () => {
      ativo = false;
    };
  }, []);

  if (layout === null) {
    return (
      <section aria-labelledby="titulo-editor-botoes">
        <h2 id="titulo-editor-botoes">Botões do painel</h2>
        {erroGeral !== null ? <p role="alert">{erroGeral}</p> : <p>Carregando botões...</p>}
      </section>
    );
  }

  const paginaAtual =
    layout.paginas.find((p) => p.id === paginaAtivaId) ?? layout.paginas[0] ?? null;
  const botaoSelecionado =
    paginaAtual !== null && celulaSelecionada !== null
      ? (paginaAtual.botoes.find(
          (b) => b.linha === celulaSelecionada.linha && b.coluna === celulaSelecionada.coluna,
        ) ?? null)
      : null;

  const selecionarPagina = (id: string) => {
    setPaginaAtivaId(id);
    setCelulaSelecionada(null);
    setRascunho(rascunhoVazio());
    setErrosCampo({});
    setAvisoAcao(null);
    setRenomeandoPagina(false);
    setConfirmandoExclusaoPagina(false);
  };

  const selecionarCelula = (linha: number, coluna: number) => {
    const existente =
      paginaAtual?.botoes.find((b) => b.linha === linha && b.coluna === coluna) ?? null;
    setCelulaSelecionada({ linha, coluna });
    setRascunho(existente !== null ? rascunhoDeBotao(existente) : rascunhoVazio());
    setErrosCampo({});
    setErroGeral(null);
    setAvisoAcao(null);
  };

  const persistirLayout = async (novoLayout: ConfigLayout): Promise<ConfigLayout> => {
    setOcupado(true);
    setErroGeral(null);
    try {
      const salvo = await api.salvarLayout(novoLayout);
      setLayout(salvo);
      return salvo;
    } finally {
      setOcupado(false);
    }
  };

  const alterarGrade = async (novaGrade: Grade) => {
    setErroGrade(null);
    setAvisoAcao(null);
    const erroLocal = validarRedimensionamentoGrade(layout, novaGrade);
    if (erroLocal !== null) {
      setErroGrade(erroLocal);
      return;
    }
    try {
      await persistirLayout({ ...layout, grade: novaGrade });
    } catch (erro) {
      const { mensagem } = parsearErroComandoLayout(erro);
      setErroGrade(mensagem);
    }
  };

  const criarPagina = async (evento: FormEvent) => {
    evento.preventDefault();
    setErroNovaPagina(null);
    if (layout.paginas.length >= MAX_PAGINAS) {
      setErroNovaPagina(`O painel pode ter no máximo ${MAX_PAGINAS} páginas.`);
      return;
    }
    const erroNome = validarNomePagina(nomeNovaPagina);
    if (erroNome !== null) {
      setErroNovaPagina(erroNome);
      return;
    }
    try {
      const salvo = await persistirLayout({
        ...layout,
        paginas: [
          ...layout.paginas,
          { id: '', nome: nomeNovaPagina.trim(), botoes: [] },
        ],
      });
      const criada = salvo.paginas[salvo.paginas.length - 1];
      if (criada !== undefined) {
        selecionarPagina(criada.id);
      }
      setCriandoPagina(false);
      setNomeNovaPagina('');
    } catch (erro) {
      const { mensagem } = parsearErroComandoLayout(erro);
      setErroNovaPagina(mensagem);
    }
  };

  const salvarRenomearPagina = async (evento: FormEvent) => {
    evento.preventDefault();
    if (paginaAtual === null) return;
    setErroRenomearPagina(null);
    const erroNome = validarNomePagina(nomeRenomearPagina);
    if (erroNome !== null) {
      setErroRenomearPagina(erroNome);
      return;
    }
    try {
      await persistirLayout({
        ...layout,
        paginas: layout.paginas.map((p) =>
          p.id === paginaAtual.id ? { ...p, nome: nomeRenomearPagina.trim() } : p,
        ),
      });
      setRenomeandoPagina(false);
      setNomeRenomearPagina('');
    } catch (erro) {
      const { mensagem } = parsearErroComandoLayout(erro);
      setErroRenomearPagina(mensagem);
    }
  };

  const confirmarApagarPagina = async () => {
    if (paginaAtual === null || layout.paginas.length <= 1) return;
    try {
      const restantes = layout.paginas.filter((p) => p.id !== paginaAtual.id);
      const salvo = await persistirLayout({ ...layout, paginas: restantes });
      setConfirmandoExclusaoPagina(false);
      const proxima = salvo.paginas[0];
      if (proxima !== undefined) {
        selecionarPagina(proxima.id);
      }
    } catch (erro) {
      setErroGeral(parsearErroComandoLayout(erro).mensagem);
    }
  };

  const salvarBotao = async (evento: FormEvent) => {
    evento.preventDefault();
    if (paginaAtual === null || celulaSelecionada === null) return;

    setAvisoAcao(null);
    const { erros, acao } = validarFormularioBotao(rascunho);
    if (acao === null) {
      setErrosCampo(erros);
      return;
    }

    const novoBotao: BotaoConfig = {
      id: botaoSelecionado?.id ?? '',
      linha: celulaSelecionada.linha,
      coluna: celulaSelecionada.coluna,
      rotulo: rascunho.rotulo.trim(),
      cor: rascunho.cor,
      acao,
    };

    const semCelula = paginaAtual.botoes.filter(
      (b) => !(b.linha === celulaSelecionada.linha && b.coluna === celulaSelecionada.coluna),
    );
    const novoLayout: ConfigLayout = {
      ...layout,
      paginas: layout.paginas.map((p) =>
        p.id === paginaAtual.id ? { ...p, botoes: [...semCelula, novoBotao] } : p,
      ),
    };

    try {
      const salvo = await persistirLayout(novoLayout);
      setErrosCampo({});
      const paginaSalva = salvo.paginas.find((p) => p.id === paginaAtual.id);
      const botaoSalvo = paginaSalva?.botoes.find(
        (b) => b.linha === celulaSelecionada.linha && b.coluna === celulaSelecionada.coluna,
      );
      if (botaoSalvo !== undefined) {
        setRascunho(rascunhoDeBotao(botaoSalvo));
      }
      setAvisoAcao('Botão salvo.');
    } catch (erro) {
      const { campo, mensagem } = parsearErroComandoLayout(erro);
      if (
        campo === 'rotulo' ||
        campo === 'cor' ||
        campo === 'caminho' ||
        campo === 'argumentos' ||
        campo === 'url' ||
        campo === 'atalho'
      ) {
        setErrosCampo({ [campo]: mensagem });
      } else if (campo === 'modificadores' || campo === 'tecla') {
        setErrosCampo({ atalho: mensagem });
      } else {
        setErrosCampo({ geral: mensagem });
      }
    }
  };

  const removerBotao = async () => {
    if (paginaAtual === null || celulaSelecionada === null || botaoSelecionado === null) return;
    setAvisoAcao(null);
    const novoLayout: ConfigLayout = {
      ...layout,
      paginas: layout.paginas.map((p) =>
        p.id === paginaAtual.id
          ? {
              ...p,
              botoes: p.botoes.filter((b) => b.id !== botaoSelecionado.id),
            }
          : p,
      ),
    };
    try {
      await persistirLayout(novoLayout);
      setRascunho(rascunhoVazio());
      setErrosCampo({});
      setAvisoAcao('Botão removido.');
    } catch (erro) {
      setErroGeral(parsearErroComandoLayout(erro).mensagem);
    }
  };

  const testarBotaoSelecionado = async () => {
    if (botaoSelecionado === null) return;
    setAvisoAcao(null);
    setErrosCampo({});
    setOcupado(true);
    try {
      await api.testarBotao(botaoSelecionado.id);
      setAvisoAcao('Ação executada no PC.');
    } catch (erro) {
      setErrosCampo({ geral: parsearErroComandoLayout(erro).mensagem });
    } finally {
      setOcupado(false);
    }
  };

  const alterado = !rascunhoIgualAoBotao(rascunho, botaoSelecionado);

  return (
    <section aria-labelledby="titulo-editor-botoes" className="editor-botoes">
      <div className="editor-topo">
        <h2 id="titulo-editor-botoes">Botões do painel</h2>
        <div className="controles-grade">
          <label htmlFor="grade-linhas">
            <span>Linhas</span>
            <select
              id="grade-linhas"
              value={layout.grade.linhas}
              disabled={ocupado}
              onChange={(e) =>
                void alterarGrade({
                  ...layout.grade,
                  linhas: Number(e.target.value),
                })
              }
            >
              {Array.from(
                { length: MAX_LINHAS - MIN_LINHAS + 1 },
                (_, i) => MIN_LINHAS + i,
              ).map((n) => (
                <option key={n} value={n}>
                  {n}
                </option>
              ))}
            </select>
          </label>

          <label htmlFor="grade-colunas">
            <span>Colunas</span>
            <select
              id="grade-colunas"
              value={layout.grade.colunas}
              disabled={ocupado}
              onChange={(e) =>
                void alterarGrade({
                  ...layout.grade,
                  colunas: Number(e.target.value),
                })
              }
            >
              {Array.from(
                { length: MAX_COLUNAS - MIN_COLUNAS + 1 },
                (_, i) => MIN_COLUNAS + i,
              ).map((n) => (
                <option key={n} value={n}>
                  {n}
                </option>
              ))}
            </select>
          </label>
        </div>
      </div>

      {erroGrade !== null && <p role="alert">{erroGrade}</p>}
      {erroGeral !== null && <p role="alert">{erroGeral}</p>}

      <div className="barra-paginas">
        <div role="tablist" aria-label="Páginas do painel" className="abas-paginas">
          {layout.paginas.map((pagina) => (
            <button
              key={pagina.id}
              type="button"
              role="tab"
              aria-selected={paginaAtual?.id === pagina.id}
              className={paginaAtual?.id === pagina.id ? 'aba ativa' : 'aba discreto'}
              onClick={() => selecionarPagina(pagina.id)}
            >
              {pagina.nome}
            </button>
          ))}
        </div>

        <div className="acoes">
          <button
            type="button"
            className="discreto"
            disabled={ocupado || layout.paginas.length >= MAX_PAGINAS}
            onClick={() => {
              setCriandoPagina(true);
              setRenomeandoPagina(false);
              setConfirmandoExclusaoPagina(false);
              setErroNovaPagina(null);
            }}
          >
            Nova página
          </button>
          <button
            type="button"
            className="discreto"
            disabled={ocupado || paginaAtual === null}
            onClick={() => {
              setRenomeandoPagina(true);
              setCriandoPagina(false);
              setConfirmandoExclusaoPagina(false);
              setNomeRenomearPagina(paginaAtual?.nome ?? '');
              setErroRenomearPagina(null);
            }}
          >
            Renomear página
          </button>
          <button
            type="button"
            className="discreto"
            disabled={ocupado || layout.paginas.length <= 1 || paginaAtual === null}
            onClick={() => {
              setConfirmandoExclusaoPagina(true);
              setCriandoPagina(false);
              setRenomeandoPagina(false);
            }}
          >
            Apagar página
          </button>
        </div>
      </div>

      {criandoPagina && (
        <form className="form-inline-pagina" onSubmit={(e) => void criarPagina(e)}>
          <label htmlFor="nome-nova-pagina">Nome da página</label>
          <input
            id="nome-nova-pagina"
            type="text"
            value={nomeNovaPagina}
            onChange={(e) => setNomeNovaPagina(e.target.value)}
            disabled={ocupado}
          />
          <div className="acoes">
            <button type="submit" disabled={ocupado}>
              Criar página
            </button>
            <button
              type="button"
              className="discreto"
              disabled={ocupado}
              onClick={() => {
                setCriandoPagina(false);
                setErroNovaPagina(null);
              }}
            >
              Cancelar
            </button>
          </div>
          {erroNovaPagina !== null && <p role="alert">{erroNovaPagina}</p>}
        </form>
      )}

      {renomeandoPagina && paginaAtual !== null && (
        <form className="form-inline-pagina" onSubmit={(e) => void salvarRenomearPagina(e)}>
          <label htmlFor="nome-editar-pagina">Novo nome da página</label>
          <input
            id="nome-editar-pagina"
            type="text"
            value={nomeRenomearPagina}
            onChange={(e) => setNomeRenomearPagina(e.target.value)}
            disabled={ocupado}
          />
          <div className="acoes">
            <button type="submit" disabled={ocupado}>
              Salvar nome
            </button>
            <button
              type="button"
              className="discreto"
              disabled={ocupado}
              onClick={() => {
                setRenomeandoPagina(false);
                setErroRenomearPagina(null);
              }}
            >
              Cancelar
            </button>
          </div>
          {erroRenomearPagina !== null && <p role="alert">{erroRenomearPagina}</p>}
        </form>
      )}

      {confirmandoExclusaoPagina && paginaAtual !== null && (
        <div className="form-inline-pagina" role="alertdialog" aria-label="Confirmar exclusão">
          <p>{`Apagar a página '${paginaAtual.nome}'?`}</p>
          <div className="acoes">
            <button
              type="button"
              disabled={ocupado}
              onClick={() => void confirmarApagarPagina()}
            >
              Confirmar exclusão
            </button>
            <button
              type="button"
              className="discreto"
              disabled={ocupado}
              onClick={() => setConfirmandoExclusaoPagina(false)}
            >
              Cancelar
            </button>
          </div>
        </div>
      )}

      {paginaAtual !== null && (
        <div className="editor-corpo">
          <div
            className="grade-editor"
            data-linhas={layout.grade.linhas}
            data-colunas={layout.grade.colunas}
            role="grid"
            aria-label={`Grade da página ${paginaAtual.nome}`}
          >
            {Array.from({ length: layout.grade.linhas }, (_, linha) =>
              Array.from({ length: layout.grade.colunas }, (_, coluna) => {
                const botao =
                  paginaAtual.botoes.find(
                    (b) => b.linha === linha && b.coluna === coluna,
                  ) ?? null;
                const selecionada =
                  celulaSelecionada?.linha === linha && celulaSelecionada?.coluna === coluna;
                return (
                  <button
                    key={`${linha}-${coluna}`}
                    type="button"
                    className={`celula-editor${botao !== null ? ' preenchida' : ''}${selecionada ? ' selecionada' : ''}`}
                    style={
                      botao !== null
                        ? {
                            backgroundColor: botao.cor,
                            color: corTextoContraste(botao.cor),
                          }
                        : undefined
                    }
                    aria-label={
                      botao !== null
                        ? `Botão ${botao.rotulo} (linha ${linha + 1}, coluna ${coluna + 1})`
                        : `Célula vazia linha ${linha + 1}, coluna ${coluna + 1}`
                    }
                    onClick={() => selecionarCelula(linha, coluna)}
                  >
                    {botao !== null ? botao.rotulo : '+'}
                  </button>
                );
              }),
            )}
          </div>

          <div className="painel-formulario-botao">
            {celulaSelecionada === null ? (
              <p>Clique em uma célula da grade para criar ou editar um botão.</p>
            ) : (
              <form className="formulario-botao" onSubmit={(e) => void salvarBotao(e)} noValidate>
                <h3>
                  {botaoSelecionado !== null
                    ? `Editar botão (linha ${celulaSelecionada.linha + 1}, coluna ${celulaSelecionada.coluna + 1})`
                    : `Novo botão (linha ${celulaSelecionada.linha + 1}, coluna ${celulaSelecionada.coluna + 1})`}
                </h3>

                <div className="campo-editor">
                  <label htmlFor="botao-rotulo">Rótulo</label>
                  <input
                    id="botao-rotulo"
                    type="text"
                    value={rascunho.rotulo}
                    disabled={ocupado}
                    onChange={(e) =>
                      setRascunho((atual) => ({ ...atual, rotulo: e.target.value }))
                    }
                  />
                  {errosCampo.rotulo !== undefined && (
                    <p className="erro-campo" role="alert">
                      {errosCampo.rotulo}
                    </p>
                  )}
                </div>

                <div className="campo-editor">
                  <label htmlFor="botao-cor">Cor</label>
                  <div className="linha-cor">
                    <input
                      type="color"
                      aria-label="Seletor de cor"
                      value={/^#[0-9a-fA-F]{6}$/.test(rascunho.cor) ? rascunho.cor : '#0ea5e9'}
                      disabled={ocupado}
                      onChange={(e) =>
                        setRascunho((atual) => ({ ...atual, cor: e.target.value }))
                      }
                    />
                    <input
                      id="botao-cor"
                      type="text"
                      value={rascunho.cor}
                      disabled={ocupado}
                      onChange={(e) =>
                        setRascunho((atual) => ({ ...atual, cor: e.target.value }))
                      }
                    />
                  </div>
                  {errosCampo.cor !== undefined && (
                    <p className="erro-campo" role="alert">
                      {errosCampo.cor}
                    </p>
                  )}
                </div>

                <div className="campo-editor">
                  <label htmlFor="botao-tipo">Tipo de ação</label>
                  <select
                    id="botao-tipo"
                    value={rascunho.tipo}
                    disabled={ocupado}
                    onChange={(e) => {
                      const novoTipo = e.target.value as TipoAcao;
                      setErrosCampo({});
                      setRascunho((atual) => ({ ...atual, tipo: novoTipo }));
                    }}
                  >
                    <option value="site">Abrir site</option>
                    <option value="programa">Abrir programa</option>
                    <option value="pasta">Abrir pasta</option>
                    <option value="atalho">Atalho de teclado</option>
                  </select>
                </div>

                {rascunho.tipo === 'site' && (
                  <div className="campo-editor">
                    <label htmlFor="botao-url">URL do site</label>
                    <input
                      id="botao-url"
                      type="url"
                      placeholder="https://example.com"
                      value={rascunho.url}
                      disabled={ocupado}
                      onChange={(e) =>
                        setRascunho((atual) => ({ ...atual, url: e.target.value }))
                      }
                    />
                    {errosCampo.url !== undefined && (
                      <p className="erro-campo" role="alert">
                        {errosCampo.url}
                      </p>
                    )}
                  </div>
                )}

                {rascunho.tipo === 'programa' && (
                  <>
                    <div className="campo-editor">
                      <label htmlFor="botao-caminho">Caminho do programa</label>
                      <input
                        id="botao-caminho"
                        type="text"
                        value={rascunho.caminho}
                        disabled={ocupado}
                        onChange={(e) =>
                          setRascunho((atual) => ({ ...atual, caminho: e.target.value }))
                        }
                      />
                      {errosCampo.caminho !== undefined && (
                        <p className="erro-campo" role="alert">
                          {errosCampo.caminho}
                        </p>
                      )}
                    </div>
                    <div className="campo-editor">
                      <label htmlFor="botao-argumentos">Argumentos (um por linha)</label>
                      <textarea
                        id="botao-argumentos"
                        rows={3}
                        value={rascunho.argumentosTexto}
                        disabled={ocupado}
                        onChange={(e) =>
                          setRascunho((atual) => ({
                            ...atual,
                            argumentosTexto: e.target.value,
                          }))
                        }
                      />
                      {errosCampo.argumentos !== undefined && (
                        <p className="erro-campo" role="alert">
                          {errosCampo.argumentos}
                        </p>
                      )}
                    </div>
                  </>
                )}

                {rascunho.tipo === 'pasta' && (
                  <div className="campo-editor">
                    <label htmlFor="botao-caminho">Caminho da pasta</label>
                    <input
                      id="botao-caminho"
                      type="text"
                      value={rascunho.caminho}
                      disabled={ocupado}
                      onChange={(e) =>
                        setRascunho((atual) => ({ ...atual, caminho: e.target.value }))
                      }
                    />
                    {errosCampo.caminho !== undefined && (
                      <p className="erro-campo" role="alert">
                        {errosCampo.caminho}
                      </p>
                    )}
                  </div>
                )}

                {rascunho.tipo === 'atalho' && (
                  <div className="campo-editor">
                    <label htmlFor="botao-atalho">Atalho de teclado</label>
                    <div className="linha-atalho">
                      <input
                        id="botao-atalho"
                        type="text"
                        readOnly
                        placeholder="Nenhum atalho definido"
                        value={formatarAtalho(rascunho.modificadores, rascunho.tecla)}
                        disabled={ocupado}
                      />
                      <button
                        ref={botaoDefinirAtalhoRef}
                        type="button"
                        disabled={ocupado}
                        onClick={() => setModalAtalhoAberta(true)}
                      >
                        Definir atalho
                      </button>
                      <button
                        type="button"
                        className="discreto"
                        disabled={ocupado}
                        onClick={() => {
                          setRascunho((atual) => ({
                            ...atual,
                            modificadores: [],
                            tecla: null,
                          }));
                          setErrosCampo((atuais) => {
                            const copia = { ...atuais };
                            delete copia.atalho;
                            return copia;
                          });
                        }}
                      >
                        Limpar
                      </button>
                    </div>
                    {ehWayland && (
                      <p className="aviso-wayland">
                        O sistema vai pedir permissão para o Decklume controlar o teclado.
                      </p>
                    )}
                    {errosCampo.atalho !== undefined && (
                      <p className="erro-campo" role="alert">
                        {errosCampo.atalho}
                      </p>
                    )}
                  </div>
                )}

                {errosCampo.geral !== undefined && (
                  <p className="erro-campo" role="alert">
                    {errosCampo.geral}
                  </p>
                )}
                {avisoAcao !== null && <p role="status">{avisoAcao}</p>}

                <div className="acoes">
                  <button type="submit" disabled={ocupado}>
                    Salvar
                  </button>
                  <button
                    type="button"
                    className="discreto"
                    disabled={ocupado || botaoSelecionado === null || alterado}
                    onClick={() => void testarBotaoSelecionado()}
                  >
                    Testar
                  </button>
                  {botaoSelecionado !== null && (
                    <button
                      type="button"
                      className="discreto"
                      disabled={ocupado}
                      onClick={() => void removerBotao()}
                    >
                      Remover
                    </button>
                  )}
                </div>
              </form>
            )}
          </div>
        </div>
      )}
      {modalAtalhoAberta && (
        <ModalAtalho
          modificadoresIniciais={rascunho.modificadores}
          teclaInicial={rascunho.tecla}
          ehWayland={ehWayland}
          aoConfirmar={(mods: ModificadorTecla[], tecla: TeclaAtalho) => {
            setRascunho((atual) => ({
              ...atual,
              modificadores: mods,
              tecla,
            }));
            setErrosCampo((atuais) => {
              const copia = { ...atuais };
              delete copia.atalho;
              return copia;
            });
            setModalAtalhoAberta(false);
            botaoDefinirAtalhoRef.current?.focus();
          }}
          aoCancelar={() => {
            setModalAtalhoAberta(false);
            botaoDefinirAtalhoRef.current?.focus();
          }}
        />
      )}
    </section>
  );
}
