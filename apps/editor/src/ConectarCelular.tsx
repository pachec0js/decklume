import { useEffect, useRef, useState } from 'react';
import { api, type Estado } from './api';
import { CartaoUsb } from './CartaoUsb';
import { CartaoWifi } from './CartaoWifi';
import { usarConvite } from './usarConvite';
import { usarUsb } from './usarUsb';

type Escolha = 'cabo' | 'wifi';

const OPCOES: { valor: Escolha; titulo: string; descricao: string }[] = [
  {
    valor: 'cabo',
    titulo: 'Pelo cabo (Android)',
    descricao: 'Mais rápido e mais seguro.',
  },
  {
    valor: 'wifi',
    titulo: 'Pelo Wi-Fi, com QR Code (Android e iPhone)',
    descricao: 'Sem cabo, na mesma rede.',
  },
];

interface Props {
  estado: Estado | null;
  ocupado: boolean;
  semServidor: boolean;
  visivel: boolean;
  pedidoId: string | null;
  executar: (acao: () => Promise<void>, aoFalhar: (erro: string) => void) => Promise<void>;
  atualizarEstado: () => Promise<Estado>;
}

const textoLinhaWifi = (situacao: Estado['situacaoWifi'], celulares: number) => {
  if (situacao !== 'ligado') return 'Wi-Fi sem conexão. Abra a opção do Wi-Fi para ver o motivo.';
  if (celulares === 0) return 'Wi-Fi ligado: nenhum celular conectado';
  return celulares === 1
    ? 'Wi-Fi ligado: 1 celular conectado'
    : `Wi-Fi ligado: ${celulares} celulares conectados`;
};

/** Escolha entre cabo e Wi-Fi. Nada liga, nada é procurado e nenhum QR nasce antes dela. */
export function ConectarCelular({
  estado,
  ocupado,
  semServidor,
  visivel,
  pedidoId,
  executar,
  atualizarEstado,
}: Props) {
  const [escolha, setEscolha] = useState<Escolha | null>(null);
  const [mostrarOutro, setMostrarOutro] = useState(false);
  const [focoPergunta, setFocoPergunta] = useState(0);
  const [erro, setErro] = useState<string | null>(null);
  const botaoWifi = useRef<HTMLButtonElement>(null);

  const situacao = estado?.situacaoWifi ?? 'desligado';
  const celulares = estado?.celularesWifi ?? 0;
  const celularesAntes = useRef(celulares);

  // Alguém entrou: o QR pedido em "Conectar outro celular" já cumpriu o papel.
  useEffect(() => {
    if (celulares > celularesAntes.current) setMostrarOutro(false);
    celularesAntes.current = celulares;
  }, [celulares]);

  const querQr = escolha === 'wifi' && (celulares === 0 || mostrarOutro);
  const servidorDoQr =
    querQr && estado !== null && situacao === 'ligado' && estado.urlWifi !== null
      ? `${estado.urlWifi}#${estado.versaoConvite}`
      : null;
  const convite = usarConvite(servidorDoQr, visivel, pedidoId);
  const usb = usarUsb(visivel, escolha === 'cabo');

  const agir = (acao: () => Promise<void>) => {
    setErro(null);
    return executar(acao, setErro);
  };

  const pedirWifi = () =>
    agir(async () => {
      await api.pedirWifi();
      const atual = await atualizarEstado();
      if (atual.situacaoWifi === 'perguntar') setFocoPergunta((vez) => vez + 1);
    });

  const escolher = (nova: Escolha) => {
    if (ocupado || nova === escolha) return;
    setErro(null);
    setEscolha(nova);
    setMostrarOutro(false);
    if (nova === 'wifi') return pedirWifi();
    // Um pedido aguardando Permitir também é um celular chegando pelo Wi-Fi.
    if (situacao !== 'desligado' && celulares === 0 && pedidoId === null) {
      return agir(api.desligarWifi);
    }
  };

  const voltarAsOpcoes = () => {
    setEscolha(null);
    setMostrarOutro(false);
    botaoWifi.current?.focus();
  };

  const mostrarLinhaWifi =
    escolha !== 'wifi' && situacao !== 'desligado' && (celulares > 0 || !ocupado);
  const conectadosNoCabo =
    escolha === 'cabo' ? [] : usb.aparelhos.filter((aparelho) => aparelho.conectado);

  return (
    <section aria-labelledby="titulo-conectar">
      <h2 id="titulo-conectar">Conectar celular</h2>
      <div className="escolha-conexao" role="group" aria-labelledby="titulo-conectar">
        {OPCOES.map(({ valor, titulo, descricao }) => (
          <button
            key={valor}
            ref={valor === 'wifi' ? botaoWifi : undefined}
            type="button"
            className="opcao-conexao"
            aria-label={titulo}
            aria-describedby={`descricao-${valor}`}
            aria-pressed={escolha === valor}
            // Sem `disabled`, que tiraria o foco de quem usa o teclado.
            aria-disabled={ocupado}
            onClick={() => escolher(valor)}
          >
            <strong>{titulo}</strong>
            <small id={`descricao-${valor}`}>{descricao}</small>
          </button>
        ))}
      </div>

      {mostrarLinhaWifi && (
        <div className="linha-conexao">
          <p>{textoLinhaWifi(situacao, celulares)}</p>
          <button
            type="button"
            className="discreto"
            disabled={ocupado}
            onClick={() => agir(api.desligarWifi)}
          >
            Desligar Wi-Fi
          </button>
        </div>
      )}
      {conectadosNoCabo.map((aparelho) => (
        <div key={aparelho.serial} className="linha-conexao">
          <p>Cabo: {aparelho.modelo ?? aparelho.serial} conectado</p>
          <button
            type="button"
            className="discreto"
            disabled={ocupado}
            onClick={() =>
              agir(async () => {
                try {
                  await api.desconectarUsb(aparelho.serial);
                } finally {
                  await usb.atualizar();
                }
              })
            }
          >
            Desconectar
          </button>
        </div>
      ))}

      {escolha === 'cabo' && (
        <CartaoUsb ocupado={ocupado} semServidor={semServidor} usb={usb} executar={executar} />
      )}
      {escolha === 'wifi' && estado !== null && (
        <CartaoWifi
          estado={estado}
          ocupado={ocupado}
          pedidoId={pedidoId}
          convite={convite}
          querQr={querQr}
          focoPergunta={focoPergunta}
          executar={executar}
          aoPedir={pedirWifi}
          aoPerguntar={() => setFocoPergunta((vez) => vez + 1)}
          aoMostrarQr={setMostrarOutro}
          aoDesligar={voltarAsOpcoes}
        />
      )}
      {erro !== null && erro !== estado?.erroWifi && <p role="alert">{erro}</p>}
    </section>
  );
}
