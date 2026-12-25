# Decklume: arquitetura

> **Status:** aprovado pelo Fabio em 08/12/2026, com a fatia 1 liberada. As demais fatias precisam de aprovação própria.

Decklume transforma um celular parado em painel de controle do PC. É open source e roda em Linux e Windows. O celular (Android ou iPhone) só abre uma página web em tela cheia.

Inspiração: Xerife Deck. Código, marca, ícones e layouts são próprios; nada é copiado de lá.

## 1. Escopo

**Decidido com o Fabio em 08/12/2026:** nome Decklume; painel web/PWA em tela cheia, por Wi-Fi ou USB; PC em Tauri (Rust + React); MVP com botões, hardware e música.

**MVP:**
- Botões: abrir programa, site ou pasta e enviar atalho de teclado, em grade editável com páginas.
- Hardware: CPU, RAM e temperatura quando o sistema fornecer.
- Música: capa, título, artista, anterior, play/pause e próxima.
- Pareamento, revogação de aparelhos, bandeja e início com o sistema.

**Fora do MVP:** relógio, clima, modo descanso, celular como caixa de som, espelhamento de vídeo, redes sociais, plugins, APK e macOS.

## 2. Componentes

```
Celular (navegador/PWA)               PC (app Tauri)
+--------------------+   HTTP + WS   +--------------------------------+
| painel React       |<------------->| servidor axum                  |
| toque -> ID botão  |  USB / Wi-Fi  |  pareamento e sessões          |
+--------------------+               |  ações | hardware | mídia      |
                                     |  config.json                   |
                                     +---------------^----------------+
                                                     | comandos Tauri
                                     +---------------+----------------+
                                     | editor React (janela do PC)    |
                                     +--------------------------------+
```

| Parte | Ferramenta | Uso |
|---|---|---|
| App do PC | Tauri 2 | Janela, bandeja, instância única, início com o sistema |
| Servidor | `axum` + `tokio` | Serve o painel embutido no binário e o WebSocket |
| Interfaces | React, TypeScript, Vite | Dois apps: `editor` (PC) e `painel` (celular) |
| Tipos comuns | `serde` + `ts-rs` | Tipos TypeScript gerados a partir do Rust |
| Hardware | `sysinfo` | Uma leitura por segundo, só com painel conectado |
| Música no Linux | MPRIS por D-Bus (`zbus`) | Qualquer player compatível |
| Música no Windows | API de sessões de mídia (GSMTC), crate `windows` | Qualquer player compatível |
| Teclas no Windows/X11 | `enigo` | Simulação de atalhos |
| Teclas no Wayland | Portal RemoteDesktop (`ashpd`) | O sistema pede autorização ao usuário |
| USB Android | `adb reverse` | Leva a porta do PC ao `localhost` do celular |

```
decklume/
  apps/editor/        apps/painel/        packages/protocolo/
  src-tauri/src/      servidor/ pareamento/ acoes/ hardware/ midia/ config/
```

Cada recurso que depende do sistema fica atrás de um trait, com implementações Linux e Windows e uma falsa para testes.

## 3. Conexão

| Modo | Android | iPhone |
|---|---|---|
| Wi-Fi | Sim, por QR code | Sim, por QR code |
| Cabo USB | Sim, com depuração USB | Não: o cabo só carrega e os dados vão por Wi-Fi |

- Porta padrão: `47800`, configurável.
- **USB:** o servidor escuta em `127.0.0.1`; o app roda `adb reverse tcp:47800 tcp:47800` e abre o painel no celular. No MVP, o `adb` é detectado no sistema, não embutido.
- **Escolha do modo (Fabio, 25/12/2026):** o app abre com duas opções, cabo ou Wi-Fi (QR), sem nenhuma marcada. O Wi-Fi só liga, e o QR só é gerado, depois que a pessoa escolhe Wi-Fi. Quem usa cabo não abre porta na rede.
- **Wi-Fi (revisto com o Fabio em 24 e 25/12/2026):** depois de escolhido, liga sem perguntar só em **rede confiável**. O app escolhe a rede (interface física, IPv4 privado e com gateway; Wi-Fi antes de cabo de rede) e, na primeira vez, pergunta se pode confiar nela. A rede é reconhecida pelo MAC do gateway mais a sub-rede (`netdev`), guardados em `redes-confiaveis.json` (`0600`). Isso evita ligar por engano em outra rede, mas não é prova contra quem falsifique o MAC. O servidor escuta **naquele IP**, nunca em `0.0.0.0`. Se a rede mudar, desliga na hora e só religa se a nova for confiável. Ligado e sem celular conectado, mostra um QR que se renova enquanto a janela está visível; com celular conectado, o QR some e só volta em **Conectar outro celular**; aparelho novo continua exigindo **Permitir** no PC.
- **Lista USB:** o celular plugado aparece sozinho; abrir o painel nele exige clicar em **Conectar**.
- Queda de conexão: o painel reconecta sozinho com espera crescente.

### Tela cheia

- **Android:** botão "Entrar em tela cheia" (Fullscreen API). O navegador exige um toque.
- **iPhone:** "Adicionar à Tela de Início"; abre sem as barras do Safari.
- **Limite:** recursos como Wake Lock e service worker exigem contexto seguro. `localhost` (USB) atende; `http://IP` (Wi-Fi) não. No Wi-Fi, o painel orienta a ajustar o bloqueio automático do aparelho. Não prometemos PWA instalável completa por Wi-Fi no Android.
- O comportamento exato por aparelho é validado na fatia 1, antes de construir o resto.
- **Resultado real (09/12/2026, Fabio, Windows do notebook de um amigo + Android):** "Entrar em tela cheia" sumiu com a barra do navegador e a de status, tanto por USB quanto por Wi-Fi. iPhone ainda não testado.

## 4. Segurança

O painel aciona coisas no PC, então este é o ponto mais sensível.

1. **O celular nunca envia comandos.** Envia só o ID de um botão; o que ele faz está na configuração do PC. Criar ou editar ações só é possível na janela do PC.
2. **Programas sem shell:** executável e argumentos separados, sem `sh -c` nem `cmd /c`. Sites aceitam só `http` e `https`.
3. **Pareamento:** segredo aleatório de uso único, válido por 2 minutos. Vai no fragmento `#` da URL do QR, que não é enviado na requisição HTTP. Há também um código digitável de 12 caracteres, porque o app da Tela de Início do iPhone pode não compartilhar dados com o Safari. O PC pede confirmação. **Exceção USB (Fabio, 09/12/2026):** ao clicar em Conectar no PC, o app cria um convite USB de uso único e abre o navegador do celular por `adb` já com `#p=<segredo>`; esse convite pareia sem código e sem confirmação, com o nome do modelo lido por `adb`. A porta do cabo também é alcançável por outros apps do celular, por isso a conexão USB em si não dá confiança: só o segredo dá.
4. **Sessão:** cada aparelho tem sua chave. Desafio-resposta HMAC-SHA256 ao conectar, e cada mensagem leva contador e HMAC contra repetição. No celular usa `@noble/hashes`, porque WebCrypto também exige contexto seguro. **Desconectar (Fabio, 24/12/2026):** Desconectar no PC remove o `adb reverse` e fecha na hora as sessões daquele celular; ele mostra "Desconectado pelo PC", não tenta reconectar sozinho e continua pareado.
5. **Origem:** o servidor valida `Host` e `Origin`, contra sites maliciosos e DNS rebinding.
6. **Limites:** tamanho de mensagem, taxa de toques e tentativas de pareamento.
7. **Dados:** chaves em arquivo separado, legível só pelo usuário. Sem telemetria, conta ou nuvem.

**Risco residual:** Wi-Fi usa HTTP. O conteúdo exibido pode ser lido por quem intercepta a rede, e um atacante ativo poderia alterar a página. Uso indicado só em rede doméstica confiável; USB é o modo mais seguro. TLS autoassinado foi descartado no MVP pelos avisos do navegador e pela instalação de certificado no celular.

## 5. Dados e protocolo

- `config.json` na pasta de configuração do usuário, com número de versão para migração e gravação atômica.
- PC para celular: `layout`, `hardware`, `midia`, `resultado`.
- Celular para PC: `pressionar {botaoId}`, `midia {anterior|alternar|proxima}`.
- Métrica indisponível vai como `null` e aparece como "indisponível", nunca como zero.

## 6. Limites conhecidos

| Ponto | Tratamento |
|---|---|
| Temperatura da CPU no Windows costuma exigir driver ou administrador | O MVP não pede administrador; mostra "indisponível" |
| Teclas no Wayland dependem do portal do ambiente gráfico | Pedir autorização; sem suporte, desativar só esse tipo de botão e explicar |
| Firewall pode bloquear o Wi-Fi | Detectar falta de conexão e mostrar instruções; nunca alterar o firewall sozinho |
| Navegador antigo | Versão mínima definida após o teste da fatia 1 |

## 7. Distribuição

GitHub Actions compila e testa em Ubuntu e Windows. Releases: `.deb`, AppImage e instalador Windows, com checksums. Sem certificado pago, o Windows pode exibir aviso do SmartScreen; o README explica. Publicar o repositório depende de autorização do Fabio.

## 8. Fatias e aceite

| # | Entrega | Pronto quando |
|---|---|---|
| 1 | Prova de conexão: Tauri + axum + página em tela cheia por Wi-Fi e USB | Um toque no celular aparece no PC; limites reais de tela cheia documentados |
| 2 | Pareamento e sessões | Sem parear, nada é aceito; mensagem repetida, origem falsa e aparelho revogado são recusados em teste |
| 3 | Botões e editor | Criar no PC aparece no celular na hora; programa, site, pasta e atalho funcionam nos dois sistemas |
| 4 | Hardware | Valores coerentes com o monitor do sistema; sem painel conectado, a coleta para |
| 5 | Música | Faixa, capa e controles funcionam com um player em cada sistema |
| 6 | Acabamento | Bandeja, início com o sistema, instaladores, README com GIF e CI verde |
| 7 | Uso de IA (proposta, não aprovada) | Ver seção 12 |
| 8 | Aprovação de IA pelo celular (proposta, não aprovada) | Ver seção 12 |

Na fatia 1 o toque só registra um evento: nenhuma ação é executada antes do pareamento existir.

**Verificação:** `cargo test`, `cargo clippy`, Vitest, Playwright no painel e teste manual em celular real. O Windows precisa de teste em máquina ou VM; CI sozinha não valida teclas nem mídia.

## 9. Ambiente atual

Verificado em 08/12/2026: Zorin OS 18.2, Rust 1.99.1, Node 22, pnpm 12 e as bibliotecas WebKitGTK, GTK e AppIndicator estão presentes. O portal RemoteDesktop existe. O `adb` foi instalado pelo Fabio em 08/12. A sessão gráfica é GNOME em Wayland (com Xwayland).

## 10. Decisões finais

- Licença: GPL-3.0.
- iPhone: somente por Wi-Fi.

## 11. Em aberto

- iPhone e máquina Windows para teste: hoje só há um celular Android. Até lá, esses dois ficam como "não validados em aparelho real".

## 12. Ideias para depois do MVP (propostas de 10/12/2026, ainda não aprovadas)

Referência: github.com/ersinkoc/phonebox (MIT), um Android antigo usado como painel. Nada daqui entra no código antes de formulário.

**Pedido do Fabio: uso de IA em porcentagem (fatia 7).**
- Um widget mostra quanto da cota de cada IA já foi usado, em %, com barra e horário em que a cota renova.
- O usuário escolhe nas configurações quais aparecem (ex.: Claude, Codex) e a ordem. Cada fonte é desligada por padrão.
- **Fonte (decidido 10/12/2026: "igual ao Habblaud", só arquivos locais, nenhum token):**
  - Claude Code: um tap de statusline (ou mod) grava `{accountId, fetchedAt, five_hour, seven_day}` (utilization em %, `resets_at` em segundos) num arquivo por conta. O Decklume lê esses arquivos; se o Habblaud já gravar em `~/.habblaud/usage/`, reaproveita.
  - Codex: lê `rate_limits` dos arquivos de sessão em `~/.codex*/sessions`. Nunca lê `auth.json` nem `config.toml`.
  - Várias contas por ferramenta são aceitas; o usuário escolhe quais mostrar.
- **Ordem (decidido 10/12/2026):** depois da TAREFA-7 (atalhos), junto dos widgets de hardware.
- Segurança: caminhos ficam só no PC. O celular recebe apenas nome, % e horário de renovação. Sem rede para fora, exceto se uma fonte exigir e o Fabio aprovar.
- Atualização: a cada 1 a 5 min, e só com painel conectado (mesma regra do hardware).

**Ideias do phonebox:**
- Widgets na grade, junto dos botões: um botão ocupa 1 célula; um widget (hardware, música, uso de IA) pode ocupar várias. Isso une as fatias 4, 5 e 7 numa estrutura só.
- Aprovar permissões de sessões de IA pelo celular (Permitir/Negar do Claude Code, via hook). É sensível: precisa de pareamento e confirmação explícita (fatia 8).
- Servidor de demonstração: modo do painel com dados falsos, para testar sem celular e sem PC conectado.
- Trocar de página pelas teclas de volume do celular, quando o navegador permitir.

**Linux (Wayland):** o notebook usa GNOME em Wayland. Atalhos de teclado (TAREFA-7) precisam do portal RemoteDesktop ou de `ydotool`/`uinput`; isso entra na especificação da TAREFA-7. Teste no Windows fica pendente até o Fabio ter máquina (férias, dez/2026).
