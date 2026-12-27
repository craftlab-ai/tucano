<p align="center">
  <img src="./tucano-logo-laranja-quadrado.png" alt="Logo Tucano" width="112" />
</p>

<h1 align="center">Tucano</h1>

<p align="center">
  IDE agêntico 100% Rust (<code>iced 0.13</code> + <code>tokio</code>), conectado à assinatura Google Antigravity exclusivamente pela CLI oficial <code>agy</code> (ACP).
</p>

<p align="center">
  <a href="https://github.com/craftlab-ai/tucano/releases/tag/v0.7.1"><img src="https://img.shields.io/badge/version-v0.7.1-orange" alt="Version v0.7.1" /></a>
  <img src="https://img.shields.io/badge/rust-stable-000000?logo=rust" alt="Rust stable" />
  <img src="https://img.shields.io/badge/platform-Windows%20x64-0078D4?logo=windows" alt="Windows x64" />
  <img src="https://img.shields.io/badge/ui-iced%200.13.1-blue" alt="iced 0.13.1" />
</p>

---

## Visão Geral

O **Tucano** é um aplicativo desktop nativo para Windows focado em fluxo de trabalho agêntico real — sem dados simulados, sem leitura de tokens internos e sem engenharia reversa. Toda integração com o backend agêntico acontece via protocolo oficial **ACP** (`agy acp --stdio`, JSON-RPC 2.0) e utilitários oficiais `agy`.

## Principais Recursos (`v0.7.1`)

- **Motor ACP persistente e multimodal (`src/acp.rs`, `src/agy.rs`):** streaming em tempo real, cancelamento (`session/cancel`), card interativo de permissões (`session/request_permission`), anexo de imagens (`.png`/`.jpg`/`.jpeg`), colagem pela área de transferência (`Ctrl+Shift+V`), `@menções` (`@diff`, `@erros`, arquivos) e `/` comandos.
- **Git worktrees paralelos (`src/worktree.rs`):** criação automática fora do repositório principal (`%LOCALAPPDATA%\Tucano\worktrees\...`), pool multi-worker ACP com turnos paralelos reais e ações de `Mesclar`/`Limpar`.
- **Editor multi-abas + LSP (`src/ui/editor.rs`, `src/lsp.rs`):** syntax highlighting (`Base16Ocean`/`InspiredGitHub`), painel **Problemas** com framing `Content-Length` em Rust puro, `Salvar (Ctrl+S)`, `Enviar seleção` ao compositor e botão `Corrigir` com diagnóstico + trecho.
- **Revisão acionável de diff (`src/model.rs`, `src/ui/artifact_pane.rs`):** `Stage`, `Unstage`, `Descartar` com confirmação inline, `Commit`, comentários inline por linha e suporte a `rename to` e caminhos com aspas.
- **Terminal ConPTY interativo (`src/pty.rs`):** sessão real com `portable-pty`, parser ANSI SGR em Rust puro, `Ctrl+C`, `Reiniciar` e `Limpar` isolados por `cwd`.
- **Busca e navegação (`src/search.rs`):** árvore recursiva expansível, busca no projeto (`Ctrl+Shift+F`) e Quick Open flutuante (`Ctrl+P`) com preview e syntax highlighting.
- **Persistência local (`src/storage.rs`):** `%APPDATA%\Tucano\state.json` (schema v2 retrocompatível com v0.6), salvamento atômico com fallback para Windows e fork/retomada de sessões.
- **Identidade visual e UI em PT-BR (`src/ui/icons.rs`, `src/theme.rs`):** tema Escuro Editorial e Claro com ícones vetoriais SVG (zero glifos quebrados/tofu no Windows).

## Download

Baixe o executável pronto para Windows x64 na página de releases:

- **[Tucano v0.7.1 (`tucano.exe`)](https://github.com/craftlab-ai/tucano/releases/tag/v0.7.1)** — binário portátil com CRT estático (sem necessidade do Visual C++ Redistributable), ícone embutido e sem janela de console em segundo plano.

> **Pré-requisitos de uso:** Windows x64, `git` e a CLI oficial [`agy`](https://antigravity.google) autenticada.

## Compilação e Verificação

```powershell
# Verificação completa (logos, glifos proibidos, cargo test & build sem warnings)
powershell -ExecutionPolicy Bypass -File scripts/verify.ps1

# Testes unitários
cargo test

# Executar em modo desenvolvimento
cargo run

# Gerar executável otimizado (target\release\tucano.exe)
cargo build --release
```

## Estrutura do Projeto

```text
Tucano/
├── src/
│   ├── main.rs              # Ponto de entrada iced
│   ├── acp.rs               # Cliente ACP persistente (agy acp --stdio)
│   ├── agy.rs               # Utilitários oficiais da CLI agy
│   ├── lsp.rs               # Cliente LSP assíncrono (framing Content-Length)
│   ├── model.rs             # Modelos de dados e parser de diff
│   ├── pty.rs               # Terminal ConPTY + parser ANSI SGR
│   ├── search.rs            # Busca de arquivos e texto no workspace
│   ├── state.rs             # Estado global e runtime por conversa
│   ├── storage.rs           # Persistência JSON atômica (schema v2)
│   ├── theme.rs             # Paletas Escuro/Claro
│   ├── worktree.rs          # Gerenciador de Git worktrees externos
│   └── ui/
│       ├── mod.rs
│       ├── artifact_pane.rs # Diff, explorador, terminal e preview
│       ├── chat.rs          # Chat, streaming e compositor multimodal
│       ├── editor.rs        # Editor multi-abas e painel Problemas
│       ├── icons.rs         # Ícones vetoriais SVG
│       ├── markdown.rs      # Renderizador Markdown com links file:///
│       ├── pages.rs         # Overlay Visão Geral e Configurações
│       ├── sidebar.rs       # Projetos, conversas e worktrees
│       └── topbar.rs        # Barra superior e ações de worktree
├── scripts/
│   └── verify.ps1           # Guardrail de logos, glifos, testes e build
├── .github/workflows/
│   ├── ci.yml               # CI Windows (verify.ps1)
│   └── release.yml          # Build e Release automática em tags v*
├── landing/                 # Landing page estática do projeto
├── maat-tower-3d/           # Subprojeto web (Vite/TS)
├── tucano-logo-*            # 12 arquivos oficiais de identidade visual (não remover)
├── AGENTS.md                # Regras e convenções para agentes de código
├── PRD.md                   # Escopo e requisitos do produto
├── STATUS.md                # Andamento, releases e decisões técnicas
└── BUGS.md                  # Histórico de bugs, causas raiz e armadilhas técnicas
```

## Documentação

- [PRD.md](./PRD.md) — escopo e regras de negócio
- [STATUS.md](./STATUS.md) — histórico de entregas e decisões
- [BUGS.md](./BUGS.md) — bugs conhecidos, corrigidos (causa raiz) e armadilhas técnicas
- [AGENTS.md](./AGENTS.md) — convenções obrigatórias de desenvolvimento e verificação
