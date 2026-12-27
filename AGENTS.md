# AGENTS.md — Tucano

## Resumo
IDE/App agêntico 100% Rust (`iced 0.13` + `tokio`), inspirado no layout do Google Antigravity e conectado à assinatura Google Antigravity via CLI oficial `agy`.

## Stack
- Linguagem: Rust (`stable-x86_64-pc-windows-msvc`)
- UI: `iced 0.13.1` (`tokio`, `image`, `svg`, `advanced`, `highlighter`)
- Dependências: `tokio`, `serde_json`, `chrono`, `rfd`, `image`, `base64`, `arboard`, `portable-pty`
- Backend Agêntico: ACP oficial persistente (`agy acp --stdio` em `src/acp.rs`) + utilitários `agy` (`agy usage`, `agy login`, `agy logout` em `src/agy.rs`)

## Regras Obrigatórias
- **Zero dados falsos:** nunca preencher conversas, logs de trabalho, diffs ou respostas simuladas/inventadas no código.
- **Zero glifos quebrados (tofu `□`):** não usar emojis/símbolos Unicode exóticos em `src/ui/`; usar sempre ícones vetoriais em `src/ui/icons.rs`.
- **Somente caminhos oficiais:** integrar a assinatura Antigravity exclusivamente pela CLI oficial `agy` (nunca ler tokens internos, nem fazer engenharia reversa de binários do host).
- **Preservar identidade:** manter os 12 arquivos `tucano-logo-*` intactos na raiz e a logo laranja (`tucano-logo-laranja-quadrado.png`) como marca principal.
- **Idioma da UI:** Português (Brasil).
- **Memória contínua (obrigatório):**
  - Ler `STATUS.md` e `BUGS.md` **antes** de alterar código.
  - A cada alteração ou correção relevante, atualizar `STATUS.md` (entregas/decisões) e `BUGS.md` (bugs abertos, bugs corrigidos com causa raiz ou novas armadilhas técnicas).

## Comandos de Verificação
- Verificação completa (obrigatório antes de concluir): `powershell -ExecutionPolicy Bypass -File scripts/verify.ps1`
- Testes unitários: `cargo test`
- Build limpo: `cargo build`
- Executar app: `cargo run`

## Mapa de Documentos
- Escopo e regras de negócio: `PRD.md`
- Andamento e decisões: `STATUS.md`
- Bugs conhecidos, bugs corrigidos (causa raiz) e armadilhas técnicas: `BUGS.md`
- **Obrigatório:** leia `STATUS.md` e `BUGS.md` antes de mexer no código e atualize-os ao concluir cada alteração ou correção relevante.
