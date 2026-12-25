import { useCallback, useEffect, useRef, useState } from 'react';
import { api, type Estado, type IntencaoLigar, type Rede, type RedeEscolhida } from './api';
import { textoDoErro } from './textoDoErro';
import type { usarConvite } from './usarConvite';

interface Props {
  estado: Estado;
  ocupado: boolean;
  pedidoId: string | null;
  convite: ReturnType<typeof usarConvite>;
  querQr: boolean;
  /** Muda quando um clique levou à pergunta; só então o foco vai para ela. */
  focoPergunta: number;
  executar: (acao: () => Promise<void>, aoFalhar: (erro: string) => void) => Promise<void>;
  aoPedir: () => void;
  aoPerguntar: () => void;
  aoMostrarQr: (mostrar: boolean) => void;
  aoDesligar: () => void;
}

const TEXTO_SITUACAO: Record<Exclude<Estado['situacaoWifi'], 'ligado'>, string> = {
  sem_rede: 'Nenhuma rede encontrada.',
  perguntar: 'Você confia nesta rede?',
  desligado: 'Wi-Fi desligado.',
  erro: 'Não foi possível ligar o Wi-Fi.',
};

export function CartaoWifi({
  estado,
  ocupado,
  pedidoId,
  convite,
  querQr,
  focoPergunta,
  executar,
  aoPedir,
  aoPerguntar,
  aoMostrarQr,
  aoDesligar,
}: Props) {
  const { situacaoWifi: situacao, redeWifi: rede, urlWifi, celularesWifi: celulares } = estado;
  const [redes, setRedes] = useState<Rede[]>([]);
  const [ipEscolhido, setIpEscolhido] = useState('');
  const [redeEmDuvida, setRedeEmDuvida] = useState<RedeEscolhida | null>(null);
  const [motivoPergunta, setMotivoPergunta] = useState<string | null>(null);
  const titulo = useRef<HTMLParagraphElement>(null);
  const [erroAcao, setErroAcao] = useState<string | null>(null);
  const [aviso, setAviso] = useState<string | null>(null);

  const atualizarRedes = useCallback(async () => {
    const lista = await api.listarRedes();
    setRedes(lista);
    setIpEscolhido((atual) =>
      lista.some((item) => item.ip === atual) ? atual : (lista[0]?.ip ?? ''),
    );
  }, []);

  // A lista acompanha a situação do Wi-Fi: rede nova, trocada ou esquecida.
  useEffect(() => {
    if (situacao === 'desligado') return;
    let ativo = true;
    atualizarRedes().catch((falha: unknown) => ativo && setErroAcao(textoDoErro(falha)));
    return () => {
      ativo = false;
    };
  }, [atualizarRedes, rede?.redeId, situacao]);

  useEffect(() => {
    if (situacao !== 'perguntar') setRedeEmDuvida(null);
    if (situacao !== 'ligado') setAviso(null);
    // Em `erro` e `desligado` a mensagem ainda pode ser da ação que levou até ali.
    if (situacao !== 'erro' && situacao !== 'desligado') setErroAcao(null);
  }, [rede?.ip, situacao]);

  // Só pergunta aberta por clique leva o foco; a que aparece sozinha não interrompe ninguém.
  useEffect(() => {
    if (focoPergunta > 0) titulo.current?.focus();
  }, [focoPergunta]);

  const abrirPergunta = (alvo: RedeEscolhida, motivo: string | null) => {
    setRedeEmDuvida(alvo);
    setMotivoPergunta(motivo);
    aoPerguntar();
  };

  const agir = (acao: () => Promise<void>) => {
    setErroAcao(null);
    setAviso(null);
    setMotivoPergunta(null);
    return executar(acao, setErroAcao);
  };

  const ligar = (alvo: RedeEscolhida, intencao: IntencaoLigar) =>
    agir(async () => {
      const resultado = await api.ligarWifi(alvo.ip, intencao, alvo.redeId);
      if (resultado.pergunta !== null) {
        abrirPergunta(resultado.pergunta, resultado.aviso);
        return;
      }
      setRedeEmDuvida(null);
      setAviso(resultado.aviso);
    });

  const desligar = (acao: () => Promise<void>) =>
    agir(async () => {
      await acao();
      aoDesligar();
    });

  const redePergunta = situacao === 'perguntar' ? rede : redeEmDuvida;
  const textoSituacao =
    redePergunta !== null
      ? TEXTO_SITUACAO.perguntar
      : situacao === 'ligado'
        ? `Ligado: ${rede?.nomeAmigavel ?? 'rede local'}${rede === null ? '' : ` (${rede.ip})`}`
        : situacao === 'desligado' && ocupado
          ? 'Ligando o Wi-Fi…'
          : TEXTO_SITUACAO[situacao];
  const redeEscolhida = redes.find((item) => item.ip === ipEscolhido);
  const jaEmUso = situacao === 'ligado' && redeEscolhida?.ip === rede?.ip;

  return (
    <section className="cartao" aria-labelledby="titulo-wifi">
      <h3 id="titulo-wifi">Wi-Fi (Android e iPhone)</h3>
      <p
        id="situacao-wifi"
        className="situacao-wifi"
        role="status"
        ref={titulo}
        tabIndex={redePergunta === null ? undefined : -1}
      >
        {textoSituacao}
      </p>

      {redePergunta !== null ? (
        <div className="pergunta-rede" role="group" aria-labelledby="situacao-wifi">
          <p className="rede-em-duvida">
            {redePergunta.nomeAmigavel} ({redePergunta.ip})
          </p>
          {motivoPergunta !== null && <p role="alert">{motivoPergunta}</p>}
          <p>Confie só na rede da sua casa. A conexão não é criptografada.</p>
          <div className="acoes">
            <button
              type="button"
              disabled={ocupado}
              onClick={() => ligar(redePergunta, 'confiar')}
            >
              Confiar e ligar
            </button>
            <button
              type="button"
              className="discreto"
              disabled={ocupado}
              onClick={() => ligar(redePergunta, 'so_desta_vez')}
            >
              Só desta vez
            </button>
            <button
              type="button"
              className="discreto"
              disabled={ocupado}
              onClick={() =>
                situacao === 'ligado' ? setRedeEmDuvida(null) : desligar(api.desligarWifi)
              }
            >
              Cancelar
            </button>
          </div>
        </div>
      ) : (
        <>
          {situacao === 'ligado' && (
            <>
              {celulares > 0 && (
                <p role="status">
                  {celulares === 1
                    ? '1 celular conectado pelo Wi-Fi'
                    : `${celulares} celulares conectados pelo Wi-Fi`}
                </p>
              )}
              {pedidoId !== null ? (
                <p>Um celular pediu para parear. Responda em Permitir ou Recusar.</p>
              ) : !querQr ? null : convite.dados !== null ? (
                <div className="painel-convite">
                  <img
                    className="qr-imagem"
                    src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(convite.dados.qrSvg)}`}
                    alt="QR code para pareamento"
                  />
                  <div className="dados-convite">
                    <p>
                      Aponte a câmera do celular para o QR. Os dois precisam estar na mesma rede.
                    </p>
                    <p>Ou digite este código no celular:</p>
                    <p className="codigo-pareamento" data-testid="codigo-pareamento">
                      {convite.dados.codigo}
                    </p>
                    <p data-testid="contagem-convite">Novo QR em {convite.restante} s</p>
                  </div>
                </div>
              ) : convite.erro !== null ? (
                <p role="alert">{convite.erro} Nova tentativa em instantes.</p>
              ) : (
                <p>Gerando o QR…</p>
              )}
              <div className="acoes">
                {celulares > 0 && (
                  <button type="button" onClick={() => aoMostrarQr(!querQr)}>
                    {querQr ? 'Esconder QR' : 'Conectar outro celular'}
                  </button>
                )}
                <button
                  type="button"
                  className="discreto"
                  disabled={ocupado}
                  onClick={() => desligar(api.desligarWifi)}
                >
                  Desligar Wi-Fi
                </button>
              </div>
            </>
          )}

          {situacao === 'erro' && estado.erroWifi !== null && <p role="alert">{estado.erroWifi}</p>}
          {situacao !== 'ligado' && !(situacao === 'desligado' && ocupado) && (
            <div className="acoes">
              <button type="button" disabled={ocupado} onClick={aoPedir}>
                Tentar de novo
              </button>
              <button
                type="button"
                className="discreto"
                disabled={ocupado}
                onClick={() => desligar(api.desligarWifi)}
              >
                Cancelar
              </button>
            </div>
          )}
        </>
      )}

      {erroAcao !== null && !(situacao === 'erro' && erroAcao === estado.erroWifi) && (
        <p role="alert">{erroAcao}</p>
      )}
      {aviso !== null && <p role="status">{aviso}</p>}

      <details className="outras-opcoes">
        <summary>Outras opções</summary>
        <div className="outras-opcoes-conteudo">
          {situacao === 'ligado' && urlWifi !== null && (
            <>
              <p>Endereço para digitar no navegador do celular:</p>
              <p className="endereco">{urlWifi}</p>
            </>
          )}
          <label htmlFor="rede">Escolher outra rede</label>
          <select
            id="rede"
            value={ipEscolhido}
            disabled={ocupado || redes.length === 0}
            onChange={(evento) => setIpEscolhido(evento.target.value)}
          >
            {redes.length === 0 && <option value="">Nenhuma rede encontrada</option>}
            {redes.map((item) => (
              <option key={`${item.nome}-${item.ip}`} value={item.ip}>
                {item.nomeAmigavel}: {item.nome} ({item.ip})
              </option>
            ))}
          </select>
          <div className="acoes">
            <button
              type="button"
              className="discreto"
              disabled={ocupado || redeEscolhida === undefined || jaEmUso}
              onClick={() => redeEscolhida !== undefined && ligar(redeEscolhida, 'ligar')}
            >
              Usar esta rede
            </button>
            <button
              type="button"
              className="discreto"
              disabled={ocupado}
              onClick={() => agir(atualizarRedes)}
            >
              Atualizar redes
            </button>
            {rede?.confiavel === true && (
              <button
                type="button"
                className="discreto"
                disabled={ocupado}
                onClick={() => desligar(api.esquecerRedeWifi)}
              >
                Esquecer esta rede
              </button>
            )}
          </div>
          <p className="cuidado">
            O Wi-Fi usa HTTP sem criptografia: no pareamento a chave trafega em texto. USB é o modo
            mais seguro.
          </p>
        </div>
      </details>
    </section>
  );
}
