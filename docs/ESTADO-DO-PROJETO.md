# Estado do projeto — Decklume

Atualizado em: 2026-12-09 (TAREFA Nº 6).

## O que está pronto

### Servidor e segurança (`crates/decklume-core`)
- `ConfigServidor` e `validar()` com erro tipado (`ErroConfiguracao`), recusando endereços não especificados (`0.0.0.0`, `::`, `::ffff:0.0.0.0`), multicast, broadcast e qualquer IPv4 fora de loopback ou RFC 1918; em IPv6 aceita apenas `::1`.
- `criar_router(config, emissor, acesso, layout, executor)` e `vincular_servidor(config, emissor, acesso, layout, executor)` compartilhando os mesmos `Arc<ControleAcesso>`, `Arc<GerenciadorLayout>` e `Arc<dyn ExecutorAcoes>` entre os servidores local (USB) e Wi-Fi.
- Rotas implementadas: `GET /api/saude`, `GET /ws` e arquivos estáticos do painel via `tower-http::services::ServeDir`.
- Middleware de `Host` em todas as rotas (403 quando ausente ou diferente do configurado; aceita `localhost:<porta>` apenas em loopback) e validação estrita de `Origin` em `/ws` antes do upgrade (403 quando ausente ou diferente de `http://<Host>`), inclusive para `parear`.
- Cabeçalhos de segurança aplicados em todas as respostas (inclusive 403 e 503): `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`, `X-Frame-Options: DENY` e `Content-Security-Policy` sem `unsafe-inline` e sem CORS liberado.
- **Persistência atômica compartilhada (`persistencia.rs`):** utilitários reaproveitados por `aparelhos.rs` e `layout.rs` — pasta `<config_dir>/decklume/` criada com `0700` e arquivos gravados atomicamente (temporário com `0600` no Unix desde a criação + `sync_all` + fechamento + `rename`), com import de `File` restrito a `#[cfg(unix)]`, e preservação de arquivos corrompidos ou com versão desconhecida em `<nome>.invalido-<timestamp>`.
- **Armazenamento de aparelhos (`aparelhos.rs`):** `aparelhos.json` com `versao: 1`, limpeza de nome (1..40 caracteres imprimíveis) e preservação automática de arquivo inválido.
- **Configuração de layout e botões (`layout.rs`):** `config.json` com `versao: 1`, padrão 3×5 com página `"Principal"` vazia, modelo `grade {linhas 1..=6, colunas 1..=8}`, `paginas` (1..=20) com `id`, `nome` (1..=24 imprimíveis) e `botoes` (`id` gerado no PC com 9 bytes do CSPRNG em `base64url`, `linha`, `coluna` única por célula, `rotulo` 1..=24 imprimíveis, `cor` `#rrggbb` e `acao` nos tipos `programa`, `site` e `pasta`, já preparado para receber `atalho` depois). Validação pura `validar_config` antes de qualquer gravação e `GerenciadorLayout` com canal `watch` para difusão de `LayoutPublico` (projeção sem `acao`).
- **Executor de ações (`acoes.rs`):** trait `ExecutorAcoes`, `ExecutorSistema` usando exclusivamente `std::process::Command` com executável e argumentos separados (sem `sh -c`, `cmd /c` ou `powershell`), `stdin`/`stdout`/`stderr` nulos e execução sem esperar término; revalidação de URL (`http`/`https` via `url::Url`) e diretório existente na hora de executar (`xdg-open` no Linux, `explorer.exe` no Windows); `ExecutorFalso` para testes determinísticos; erros genéricos `ErroAcao` sem expor caminhos, URLs ou argumentos.
- **Sessão e HMAC (`sessao.rs`):** desafio aleatório de 32 bytes (`getrandom`) único por conexão em `ola`, autenticação HMAC-SHA256 (`decklume-auth-v1\n<desafio>`), MAC por mensagem (`decklume-msg-v1\n<desafio>\n<contador>\n<json_canonico_sem_mac>`), comparação em tempo constante (`subtle`) e contador `u64` estritamente crescente (`>= 1`).
- **Pareamento e controle de acesso (`pareamento.rs`):** convite QR/código único e convite USB independente (`ConviteUsbCriado`, 32 bytes CSPRNG, validade de 120 s, uso único, resposta direta `PareadoDireto`), limite global de 10 tentativas/minuto, prazo de autenticação de 10 s, registro atômico de sessões ativas e revogação imediata derrubando conexões abertas.
- **Conexão USB (`usb.rs`):** `usb::conectar` lê `ro.product.model` via `adb`, cria convite USB no `ControleAcesso`, abre `http://localhost:47800/#p=<segredo>` pelo `am start`, cancela o convite em caso de falha e mascara `#p=...` em erros do `adb`.
- **Protocolo v2 (`protocolo.rs` / `servidor.rs`):** recusa de campos desconhecidos (`deny_unknown_fields`), limite de entrada cliente → PC mantido em 4096 bytes (`TAMANHO_MAXIMO_MENSAGEM`) e limite de saída PC → celular de 256 KiB (`TAMANHO_MAXIMO_MENSAGEM_SERVIDOR`) para comportar layouts grandes, 20 mensagens/s, 8 conexões WebSocket simultâneas, envio imediato de `Layout` após `Autenticado` e a cada alteração salva no PC (nunca contendo `acao`), tratamento de `pressionar` executando a ação via `spawn_blocking` e respondendo `Resultado { seq, ok, erro }` com `CodigoErroAcao` (`botao_desconhecido` / `acao_falhou`) sem vazar caminhos ou argumentos. Nenhuma mensagem do WebSocket altera a configuração.
- Programa de prova `crates/decklume-core/examples/prova.rs` atualizado com `GerenciadorLayout` e `ExecutorSistema`.
- Suíte unitária (`--lib`) com 58 testes (inclui `buscar_botao_acha_em_qualquer_pagina_e_devolve_none_para_id_desconhecido` e `layout_publico_nunca_contem_acao_caminho_url_ou_argumentos_na_serializacao`) e suíte de integração `crates/decklume-core/tests/websocket.rs` com 23 testes em `127.0.0.1:0`.

### App do PC (`src-tauri` e `apps/editor`)
- `src-tauri`: além dos comandos de rede, USB e pareamento, expõe `obter_layout`, `salvar_layout` (com erro estruturado `ErroComandoLayout { campo, mensagem }`) e `testar_botao` (executa a ação no PC sem passar pelo celular). Suíte unitária com 7 testes.
- `apps/editor`: componente `EditorLayout` com controles de grade (1–6 × 1–8), abas de páginas (criar, renomear, apagar com confirmação), grade clicável e formulário por célula com rótulo, cor, tipo de ação (`site`, `programa` com argumentos um por linha, `pasta`), botões **Salvar**, **Testar** e **Remover** e validação exibida no campo correspondente (`validacaoLayout.ts`).
- Suíte Vitest do editor com 13 testes (10 em `apps/editor/src/App.test.tsx` e 3 em `apps/editor/src/EditorLayout.test.tsx`).

### Painel web (`apps/painel`)
- Configuração Vite + Vitest (`fsModuleCache: false`) + TypeScript estrito compartilhando o `package.json` da raiz, com saída em `apps/painel/dist`.
- Criptografia no cliente (`cripto.ts`) usando exclusivamente `@noble/hashes` (`hmac` + `sha256`), sem WebCrypto, com vetores de JSON canônico e HMAC-SHA256 idênticos aos do Rust.
- Leitura automática de `#p=<segredo>` com apagamento imediato via `history.replaceState` e pareamento por código/nome.
- Após autenticado, desenha a grade da página atual ocupando a tela com os botões nas posições exatas, troca de página por abas inferiores e deslize horizontal, retorno curto (**OK**, **Erro** ou **Indisponível**) no botão tocado e atualização imediata ao receber novo `layout` (mantendo a página atual se ainda existir).
- Suíte Vitest do painel atualizada (5 testes em `apps/painel/src/protocolo.test.ts` e 14 em `apps/painel/src/App.test.tsx`, 19 no total).

### CI e versão portátil para Windows (TAREFA Nº 3)
- `.github/workflows/ci.yml` e `.github/workflows/portatil-windows.yml`, `LEIA-ME-WINDOWS.txt` e busca de `adb` ao lado do executável em `crates/decklume-core/src/usb.rs`.

## Decisões técnicas da TAREFA Nº 6
- **Reaproveitamento da persistência atômica (`persistencia.rs`):** gravação temporária + `sync_all` + `rename` e preservação de arquivos inválidos com `0700`/`0600` no Unix foram extraídas de `aparelhos.rs` para módulo interno compartilhado com `layout.rs`.
- **Projeção pública estrita (`LayoutPublico`):** o celular nunca recebe `acao`, caminhos, URLs ou argumentos; IDs de páginas e botões são gerados no PC (9 bytes CSPRNG em `base64url`) e o WebSocket não aceita mensagens de alteração de layout.
- **Limite de tamanho assimétrico:** entrada cliente → PC continua limitada a `4096` bytes (`TAMANHO_MAXIMO_MENSAGEM`), enquanto a saída PC → celular usa `TAMANHO_MAXIMO_MENSAGEM_SERVIDOR` (`262_144` bytes / 256 KiB) para suportar até 20 páginas × 48 botões.
- **Difusão reativa por `tokio::sync::watch`:** cada sessão autenticada assina `GerenciadorLayout::assinar()` antes do envio de `Autenticado` e recebe imediatamente o snapshot inicial e toda atualização futura salva pelo editor.
- **CSP estrita preservada:** `style-src 'self'` permanece sem `unsafe-inline`; layouts dinâmicos da grade usam atributos `data-linhas`/`data-colunas` no CSS e cores dinâmicas usam a propriedade `style` do React (CSSOM).

## Decisões técnicas da TAREFA Nº 5
- **Convites QR e USB independentes:** `ControleAcesso` mantém `convite_qr` e `convite_usb` separados (no máximo um de cada ativo simultaneamente). Criar um novo convite QR substitui apenas o convite QR anterior; criar um novo convite USB substitui apenas o convite USB anterior.
- **Pareamento direto via USB:** o convite USB não possui código digitável; aceita apenas o segredo de 32 bytes e grava o aparelho com o modelo lido pelo PC (`adb -s <serial> shell getprop ro.product.model`, fallback `"Celular USB"`), ignorando o nome enviado pelo celular e respondendo `pareado` sem confirmação manual.
- **QR exclusivo com Wi-Fi:** `criar_convite` recusa gerar convite quando o Wi-Fi está desligado, evitando URLs com `127.0.0.1` no QR; `desligar_wifi` cancela eventual convite QR ativo.
- **Correções de CI:** `File` em `aparelhos.rs` isolado com `#[cfg(unix)]` para eliminar warning de import não usado no Windows; `conviteAtivo` unificado no `apps/editor/src/App.tsx` (`{ dados, restante }`) para eliminar a renderização intermediária de `Expira em 0 s` antes do `useEffect`.

## Decisões técnicas da TAREFA Nº 4
- **JSON canônico sem `mac`:** objeto compacto sem espaços extras e com as chaves do payload em ordem alfabética ASCII fixa (`{"botaoId":...,"contador":...,"seq":...,"tipo":"pressionar"}`), garantindo serialização determinística e idêntica entre `serde_json` (Rust) e `JSON.stringify` (TypeScript).
- **Registro atômico de sessão ativa:** a verificação da chave em `aparelhos` e o registro do canal `oneshot` de revogação ocorrem sob o mesmo lock do mutex em `ControleAcesso::autenticar_e_registrar`, evitando janela de corrida com `revogar_aparelho`.
- **QR code seguro no editor:** o SVG gerado em Rust é renderizado por `<img src="data:image/svg+xml;charset=utf-8,..." />`, compatível com `img-src 'self' data:` da CSP do Tauri e sem uso de `dangerouslySetInnerHTML`.
- **Risco residual documentado:** o Wi-Fi opera em HTTP puro (a chave trafega em texto plano no pareamento por Wi-Fi); uso recomendado apenas em rede doméstica confiável, sendo USB o modo mais seguro.

## Pendências e próximos passos
- Executar teste ponta a ponta no Linux (criar botão de site `https://example.com` e pasta home no editor, tocar pelo painel e observar abrir).
- Fatia 3b (TAREFA Nº 7): atalhos de teclado (`enigo` / portal RemoteDesktop Wayland).
- Conferir CI verde no GitHub e gerar novo ZIP portátil para teste em Windows real; iPhone também segue pendente de validação em aparelho real.
- O `adb reverse` continua no celular se o app fechar sem **Desconectar**; some ao retirar o cabo.
