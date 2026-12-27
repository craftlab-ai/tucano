# PRD — Tucano

## Objetivo
Construir um aplicativo desktop 100% Rust leve e nativo no estilo do Google Antigravity, capaz de gerenciar projetos/conversas, inspecionar arquivos, revisar e agir sobre `git diff`, rodar terminal interativo ConPTY, orquestrar Git worktrees em paralelo e conversar com agentes reais usando a assinatura oficial do Google Antigravity (via `agy` CLI, nos moldes da integração do Orca).

## Escopo (v0.7)
- [x] Shell nativo em 3 colunas (sidebar de projetos/conversas, chat central, painel lateral retrátil)
- [x] Tema Escuro Editorial e Claro alternáveis com identidade Tucano Laranja e ícones SVG (`src/ui/icons.rs`)
- [x] Painel lateral com abas reais: Resumo, Editor, Revisão (`git status`/`diff` acionável), Terminal (ConPTY interativo real), Navegador e Arquivos (com botão `Navegador` para `.html`)
- [x] Overlay flutuante de Visão Geral e histórico de navegação (`←` / `→`)
- [x] Integração oficial com assinatura Google Antigravity via **ACP (`agy acp --stdio`)** (pool multi-worker paralelo em `src/acp.rs`):
  - Handshake `initialize` com detecção de `promptCapabilities` (`image` e `embeddedContext`) + `session/new` / `session/load` / `session/fork` persistente + detecção real do tier (`Google AI Pro`), modelos e níveis de esforço (`Low`/`Medium`/`High`/`XHigh`)
  - Pool multi-worker: worker `"main"` compartilhado + workers dedicados `"wt-<conv_id>"` por Git worktree com fila pré-init
  - Reconexão automática ACP com backoff (`attempt 1..5`) e retomada transparente da conversa ativa
  - Streaming ao vivo via `iced::Subscription` (`agent_message_chunk`, `agent_thought_chunk`, `tool_call*`, `usage_update`) com estado `ConvRuntime` isolado por conversa
  - 4 modos oficiais (`Auto` padrão, `Aceitar edições`, `Revisar`, `Planejar`), botão **Parar** (`session/cancel`) e card interativo de `session/request_permission`
  - Indicador de cota (`agy usage`) e janela de contexto (`usage_update`) na barra inferior
  - Renderizador Markdown em `src/ui/markdown.rs` com cabeçalhos, listas, blocos de código, negrito e links `file:///` clicáveis
- [x] **Trilha A — Produtividade no Fluxo Agêntico:**
  - Compositor rico com popup `@menções` (arquivos do workspace, `@diff` e `@erros`), popup `/` comandos (`/clear`, `/review`, `/diff`, `/run`, `/worktree`, `/plan`, `/fix-errors`) e navegação por teclado
  - Imagens no chat via anexo (`.png`/`.jpg`/`.jpeg`) e área de transferência (`Ctrl+Shift+V`), miniaturas no compositor/mensagens e envio nativo `image` base64 + `resource` no ACP
  - Revisão acionável no Diff: `staged`/`unstaged`/`untracked`, ações `Stage`, `Unstage`, `Descartar` (com confirmação inline), `Commit`, comentários inline por linha e botão `Enviar comentários (N)` ao agente
- [x] **Trilha B — Paralelismo Real (estilo Orca):**
  - Gerenciador de Git worktrees (`src/worktree.rs`) criando worktrees externos em `%LOCALAPPDATA%\Tucano\worktrees\<repo>-<hash>\<slug>` (branch `tucano/<slug>`)
  - Execução simultânea de múltiplos turnos `agy acp --stdio` com indicadores de streaming/permissão na sidebar
  - Ações de `Mesclar` (`git merge --no-ff`) e `Limpar` (encerra worker ACP + fecha PTY + remove worktree) na barra superior
- [x] **Trilha C — IDE & Terminal Nativo:**
  - Terminal ConPTY interativo real (`src/pty.rs`, `portable-pty`) com parser ANSI SGR em Rust puro, ring buffer de 2.000 linhas, `Ctrl+C`, `Reiniciar` e `Limpar`, isolado por `cwd` (projeto ou worktree)
  - Quick Open (`Ctrl+P`) expandido (`860px`) com navegação por teclado (`↑`/`↓`/`Enter`) e preview lateral com syntax highlighting (`iced::highlighter`)
  - Cliente LSP assíncrono (`src/lsp.rs`) com framing `Content-Length`, suporte a `rust-analyzer`, `typescript-language-server` e `pyright-langserver`, painel **Problemas** no editor, botão `Corrigir` (envia diagnóstico + trecho ao agente) e toggle em Configurações
- [x] Persistência local em JSON (`%APPDATA%\Tucano\state.json`, schema v2 retrocompatível com v0.6) com projetos, conversas, worktrees, servidores MCP e preferências de tema/modo/modelo/LSP (`src/storage.rs`)
- [x] **Servidores MCP (Model Context Protocol):** gerenciamento pela página de Configurações (`src/mcp.rs`, `src/ui/pages.rs`) com suporte a transportes `Stdio` (local) e `HTTP` (remoto), detecção automática de `mcpCapabilities` no handshake `initialize` do ACP e envio dinâmico de `mcpServers` em `session/new`, `session/load` e `session/fork` (`src/acp.rs`)
- [x] Fork de conversas com clonagem de histórico e `session/fork` ACP (botões no topo e na sidebar)
- [x] Editor de código multi-abas com syntax highlighting (`iced::highlighter`), indicador de alteração, posição `Ln/Col`, salvar (`Ctrl+S`), envio de seleção ao chat e abertura de `.html` no navegador (`src/ui/editor.rs`)
- [x] Árvore de arquivos recursiva expansível e busca de texto no projeto (`Ctrl+Shift+F`) (`src/search.rs`)

## Fora de Escopo (Agora)
- Engenharia reversa de binários ou leitura direta de credenciais internas do Antigravity
- WebView/Chromium embutido na aba Navegador
- Conexão direta por chaves de API avulsas (BYOK)
- Companion mobile ou controle remoto via rede

## Regras de Negócio
- Todo dado mostrado na tela deve vir de execução real (sistema de arquivos, `git`, ConPTY PowerShell, servidores LSP ou `agy`).
- Se o `agy` ou um servidor LSP não estiver instalado/autenticado, exibir orientação clara em vez de simular resposta.
- Comandos locais `/clear`, `/review`, `/diff`, `/run <cmd>`, `/worktree <nome>` e `/plan` funcionam mesmo offline.
