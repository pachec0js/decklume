import { describe, expect, it } from 'vitest';
import {
  calcularMacPressionar,
  calcularProvaAutenticacao,
  codificarBase64Url,
  decodificarBase64Url,
  jsonCanonicoPressionarSemMac,
} from './cripto';
import {
  interpretarMensagemServidor,
  montarUrlWebSocket,
  serializarAutenticar,
  serializarParearComCodigo,
  serializarParearComSegredo,
  serializarPressionarAssinado,
} from './protocolo';

function chaveVetor(): Uint8Array {
  const bytes = new Uint8Array(32);
  for (let i = 0; i < 32; i += 1) {
    bytes[i] = i;
  }
  return bytes;
}

describe('protocolo e criptografia do painel', () => {
  it('deriva a URL do WebSocket a partir de window.location', () => {
    expect(montarUrlWebSocket({ protocol: 'http:', host: '127.0.0.1:47800' })).toBe(
      'ws://127.0.0.1:47800/ws',
    );
    expect(montarUrlWebSocket({ protocol: 'https:', host: 'painel.local:8443' })).toBe(
      'wss://painel.local:8443/ws',
    );
  });

  it('produz JSON canônico idêntico ao Rust (chaves ordenadas sem espaços)', () => {
    expect(jsonCanonicoPressionarSemMac('teste', 1, 1)).toBe(
      '{"botaoId":"teste","contador":1,"seq":1,"tipo":"pressionar"}',
    );
    expect(jsonCanonicoPressionarSemMac('btn_01-A', 42, 7)).toBe(
      '{"botaoId":"btn_01-A","contador":7,"seq":42,"tipo":"pressionar"}',
    );
  });

  it('calcula vetores HMAC-SHA256 idênticos aos vetores fixos do Rust', () => {
    const chave = chaveVetor();
    expect(codificarBase64Url(chave)).toBe(
      'AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8',
    );
    expect(
      decodificarBase64Url('AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8'),
    ).toEqual(chave);

    const desafio1 = 'AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA';
    const desafio2 = 'dGVzdGUtZGVzYWZpby1kZWNrbHVtZS0xMjM0NTY3ODk';
    expect(calcularProvaAutenticacao(chave, desafio1)).toBe(
      'U4XYYl6Fwj7hZgsEDm8vErEAqpH6TaRfXAUFtUEro_4',
    );
    expect(calcularMacPressionar(chave, desafio1, 'teste', 1, 1)).toBe(
      'kPZ65TN67rmDmb8s0Q0ENzTK23BHFnahlOm3CRQe5Xc',
    );
    expect(calcularProvaAutenticacao(chave, desafio2)).toBe(
      'KzOx0_BIKLj1_DR4tqMVfXz9Y9j9YmbL6RLRHvKoTLs',
    );
    expect(calcularMacPressionar(chave, desafio2, 'btn_01-A', 42, 7)).toBe(
      'v6UWBd1mHQ3iCKSwCPrk33f59hnwEr8Z6Ccn3QfM228',
    );
  });

  it('serializa pareamento, autenticação e pressionar assinado', () => {
    const chave = chaveVetor();
    expect(JSON.parse(serializarParearComSegredo('seg', 'Celular'))).toEqual({
      tipo: 'parear',
      segredo: 'seg',
      nome: 'Celular',
    });
    expect(JSON.parse(serializarParearComCodigo('ABCD1234EFGH', 'iPhone'))).toEqual({
      tipo: 'parear',
      codigo: 'ABCD1234EFGH',
      nome: 'iPhone',
    });
    expect(JSON.parse(serializarAutenticar('ap-1', 'prova-1'))).toEqual({
      tipo: 'autenticar',
      aparelhoId: 'ap-1',
      prova: 'prova-1',
    });

    const msg = JSON.parse(
      serializarPressionarAssinado(
        chave,
        'AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA',
        'teste',
        3,
        5,
      ),
    );
    expect(msg.tipo).toBe('pressionar');
    expect(msg.botaoId).toBe('teste');
    expect(msg.seq).toBe(3);
    expect(msg.contador).toBe(5);
    expect(typeof msg.mac).toBe('string');
    expect(msg.mac.length).toBeGreaterThan(20);
  });

  it('valida mensagens válidas e descarta formatos inválidos do servidor v2', () => {
    expect(
      interpretarMensagemServidor({
        tipo: 'ola',
        versaoProtocolo: 2,
        desafio: 'desaf-1',
      }),
    ).toEqual({
      tipo: 'ola',
      versaoProtocolo: 2,
      desafio: 'desaf-1',
    });
    expect(interpretarMensagemServidor({ tipo: 'aguardando_confirmacao' })).toEqual({
      tipo: 'aguardando_confirmacao',
    });
    expect(
      interpretarMensagemServidor({
        tipo: 'pareado',
        aparelhoId: 'ap-1',
        chave: 'chave-1',
      }),
    ).toEqual({
      tipo: 'pareado',
      aparelhoId: 'ap-1',
      chave: 'chave-1',
    });
    expect(interpretarMensagemServidor({ tipo: 'autenticado' })).toEqual({
      tipo: 'autenticado',
    });
    expect(
      interpretarMensagemServidor({ tipo: 'resultado', seq: 2, ok: true }),
    ).toEqual({
      tipo: 'resultado',
      seq: 2,
      ok: true,
    });
    expect(
      interpretarMensagemServidor({
        tipo: 'resultado',
        seq: 3,
        ok: false,
        erro: 'acao_falhou',
      }),
    ).toEqual({
      tipo: 'resultado',
      seq: 3,
      ok: false,
      erro: 'acao_falhou',
    });
    expect(
      interpretarMensagemServidor({
        tipo: 'resultado',
        seq: 4,
        ok: false,
        erro: 'atalho_indisponivel',
      }),
    ).toEqual({
      tipo: 'resultado',
      seq: 4,
      ok: false,
      erro: 'atalho_indisponivel',
    });
    expect(
      interpretarMensagemServidor({
        tipo: 'resultado',
        seq: 5,
        ok: false,
        erro: 'ocupado',
      }),
    ).toEqual({
      tipo: 'resultado',
      seq: 5,
      ok: false,
      erro: 'ocupado',
    });
    expect(
      interpretarMensagemServidor({
        tipo: 'layout',
        revisao: 2,
        grade: { linhas: 3, colunas: 5 },
        paginas: [
          {
            id: 'principal',
            nome: 'Principal',
            botoes: [
              {
                id: 'btn-1',
                linha: 0,
                coluna: 2,
                rotulo: 'Docs',
                cor: '#0ea5e9',
              },
            ],
          },
        ],
      }),
    ).toEqual({
      tipo: 'layout',
      revisao: 2,
      grade: { linhas: 3, colunas: 5 },
      paginas: [
        {
          id: 'principal',
          nome: 'Principal',
          botoes: [
            {
              id: 'btn-1',
              linha: 0,
              coluna: 2,
              rotulo: 'Docs',
              cor: '#0ea5e9',
            },
          ],
        },
      ],
    });
    expect(
      interpretarMensagemServidor({ tipo: 'erro', codigo: 'nao_autorizado' }),
    ).toEqual({
      tipo: 'erro',
      codigo: 'nao_autorizado',
    });
    expect(
      interpretarMensagemServidor({ tipo: 'erro', codigo: 'desconectado_pelo_pc' }),
    ).toEqual({
      tipo: 'erro',
      codigo: 'desconectado_pelo_pc',
    });

    expect(interpretarMensagemServidor(null)).toBeNull();
    expect(interpretarMensagemServidor([])).toBeNull();
    expect(
      interpretarMensagemServidor({ tipo: 'ola', versaoProtocolo: 1, desafio: 'x' }),
    ).toBeNull();
    expect(
      interpretarMensagemServidor({ tipo: 'ola', versaoProtocolo: 2, desafio: '' }),
    ).toBeNull();
    expect(
      interpretarMensagemServidor({ tipo: 'pareado', aparelhoId: '', chave: 'k' }),
    ).toBeNull();
    expect(
      interpretarMensagemServidor({ tipo: 'resultado', seq: -1, ok: true }),
    ).toBeNull();
    expect(
      interpretarMensagemServidor({ tipo: 'resultado', seq: 1, ok: 'sim' }),
    ).toBeNull();
    expect(
      interpretarMensagemServidor({
        tipo: 'resultado',
        seq: 1,
        ok: false,
        erro: 'codigo_invalido',
      }),
    ).toBeNull();
    expect(
      interpretarMensagemServidor({
        tipo: 'layout',
        revisao: 1,
        grade: { linhas: 0, colunas: 5 },
        paginas: [{ id: 'p1', nome: 'Principal', botoes: [] }],
      }),
    ).toBeNull();
    expect(
      interpretarMensagemServidor({
        tipo: 'layout',
        revisao: 1,
        grade: { linhas: 2, colunas: 2 },
        paginas: [
          {
            id: 'p1',
            nome: 'Principal',
            botoes: [
              { id: 'b1', linha: 2, coluna: 0, rotulo: 'Fora', cor: '#0ea5e9' },
            ],
          },
        ],
      }),
    ).toBeNull();
    expect(
      interpretarMensagemServidor({ tipo: 'erro', codigo: 'outro' }),
    ).toBeNull();
    expect(interpretarMensagemServidor({ tipo: 'desconhecido' })).toBeNull();
  });
});
