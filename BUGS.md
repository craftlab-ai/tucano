# BUGS & ARMADILHAS — Tucano

> **Regra de uso (obrigatória para agentes):**
> Leia este arquivo **antes** de alterar qualquer código. Sempre que encontrar um bug, corrigir uma falha ou descobrir uma armadilha técnica, atualize a seção correspondente antes de concluir a tarefa.

---

## Bugs Conhecidos / Em Aberto

No momento não há bugs abertos catalogados. Quando um novo problema for identificado e não for corrigido no mesmo turno, registre-o aqui usando o modelo no final do arquivo.

---

## Bugs Corrigidos & Causa Raiz

### 1. Glifos quebrados (tofu `□`) na UI no Windows
- **Versão / Origem:** `v0.2`
- **Sintoma:** Ícones em Unicode exótico apareciam como caixas `□` na fonte padrão do Windows.
- **Causa raiz:** A fonte de sistema utilizada pelo `iced` no Windows não possui cobertura para símbolos Unicode exóticos.
- **Correção & arquivos:** Substituídos os glifos proibidos por ícones vetoriais SVG em `src/ui/icons.rs`.
- **Prevenção / teste:** `scripts/verify.ps1` (etapa `[2/4]`) bloqueia a lista de glifos proibidos em `src/ui/*.rs`.

### 2. Bloqueio de UI e ausência de streaming em `agy -p`
- **Versão / Origem:** `v0.4`
- **Sintoma:** Chamadas bloqueantes via `agy -p` impediam streaming em tempo real e interação com permissões/perguntas do agente.
- **Causa raiz:** Execução por subprocesso único bloqueante em vez de protocolo persistente bidirecional.
- **Correção & arquivos:** Migrado para cliente ACP persistente (`agy acp --stdio`, JSON-RPC 2.0) em `src/acp.rs`, com streaming via `iced::Subscription`, cancelamento (`session/cancel`) e card de permissões (`session/request_permission`).
- **Prevenção / teste:** Testes unitários em `src/acp.rs` cobrindo fluxo ACP.

### 3. Falha de `fs::rename` sobre arquivo existente no Windows (`state.json`)
- **Versão / Origem:** `v0.5`
- **Sintoma:** Salvamento atômico de `%APPDATA%\Tucano\state.json` podia falhar ao sobrescrever um arquivo já existente.
- **Causa raiz:** No Windows, `std::fs::rename` pode falhar quando o destino já existe.
- **Correção & arquivos:** Implementado fallback em `src/storage.rs` que remove o destino existente apenas quando o primeiro `fs::rename(&tmp_path, path)` falha e tenta novamente.
- **Prevenção / teste:** Teste unitário em `src/storage.rs` validando sobrescrita de arquivo existente no caminho de substituição atômica no Windows.

### 4. Falha ao retomar sessão ACP expirada via `session/load`
- **Versão / Origem:** `v0.5`
- **Sintoma:** Retomar uma conversa persistida podia falhar quando a sessão anterior não existia mais no servidor ACP.
- **Causa raiz:** O ID da sessão salva pode ficar inválido/desconhecido entre execuções do backend ACP.
- **Correção & arquivos:** Adicionado fallback automático de `session/load` para `session/new` controlado por `should_fallback_load_to_new` em `src/acp.rs`, além de reconexão automática com aviso na barra de status.
- **Prevenção / teste:** Teste unitário `load_session_fallback_and_bootstrap` em `src/acp.rs`.

### 5. EOF travado no ConPTY do Windows
- **Versão / Origem:** `v0.7`
- **Sintoma:** O leitor do terminal embutido não recebia EOF corretamente ao encerrar o shell no Windows.
- **Causa raiz:** Manter o handle `slave` do ConPTY aberto no processo pai impede a entrega de EOF.
- **Correção & arquivos:** Descarte imediato (`drop`) do handle `slave` após o spawn da sessão em `src/pty.rs`.
- **Prevenção / teste:** Manter o `drop(slave)` logo após criar o processo filho em `src/pty.rs`.

### 6. Poluição de `git status` e busca duplicada por Git worktrees
- **Versão / Origem:** `v0.7`
- **Sintoma:** Criar worktrees dentro do repositório principal polui `git status` e duplica arquivos na árvore/busca.
- **Causa raiz:** Worktrees armazenados dentro do workspace monitorado são tratados como conteúdo local do repositório.
- **Correção & arquivos:** Git worktrees isolados fora do repositório principal, em `%LOCALAPPDATA%\Tucano\worktrees\...`, gerenciados por `src/worktree.rs`.
- **Prevenção / teste:** Testes unitários de `worktree` executados em `cargo test`.

### 7. Teste `consumes_extended_sgr_256_and_truecolor_without_leaking_subargs` falhando em `src/pty.rs`
- **Data / Versão:** `2026-12-26` (`v0.7.0`)
- **Sintoma:** `cargo test` falhava em `src/pty.rs:569` (`left: "Texto256 TrueColor "`, `right: "Texto256"`).
- **Causa raiz:** `apply_sgr` consumia corretamente os subargumentos de `38;5;31` e `38;2;0;1;32`, e `collapse_line` agrupava caracteres contíguos de mesmo `AnsiStyle` em um único span; o teste esperava spans separados na mesma linha.
- **Correção & arquivos:** Separados os casos de teste por linha em `src/pty.rs` (incluindo cobertura para a forma `38:2::0:1:32` com dois-pontos) validando 1 span exato por linha.
- **Prevenção / teste:** Validado com `powershell -ExecutionPolicy Bypass -File scripts/verify.ps1` (52/52 testes passando sem warnings).

### 8. Overflow horizontal na toolbar do Editor (P0)
- **Data / Versão:** `2026-12-28` (`v0.10.0`)
- **Sintoma:** Com o painel lateral em largura padrão (`520px`), os botões de ação do Editor (`Salvar`, `Definição`, `Hover`, `Completar`, `Renomear`, `Enviar seleção`, `Navegador`, indicador `Ln/Col`) ultrapassavam a largura disponível e ficavam cortados/truncados.
- **Causa raiz:** Todos os controles da toolbar estavam em uma única `row!` horizontal rígida sem quebra de linha nem compactação por faixa.
- **Correção & arquivos:** Reestruturada a toolbar do Editor em `src/ui/editor.rs` com layout responsivo em duas faixas compactas e splitter redimensionável do painel lateral em `src/ui/mod.rs` / `src/state.rs` (`panel_width` clampado em `360..=920px` e persistido em `src/storage.rs`).
- **Prevenção / teste:** Testes unitários de redimensionamento/clamp/persistência (`panel_splitter_drag_resizes_clamps_and_persists`) em `src/state.rs` e verificação visual no release.

### 9. Vazamento do painel lateral (Editor/Revisão/Terminal/Navegador) em páginas de sistema (P0)
- **Data / Versão:** `2026-12-28` (`v0.10.0`)
- **Sintoma:** Ao navegar para `Configurações`, `Automações` ou `Customizações`, o painel lateral da conversa permanecia visível ocupando metade da tela e comprimindo o conteúdo da página de sistema.
- **Causa raiz:** A renderização do painel lateral checava apenas `self.panel_open` sem restringir à página ativa `Page::Conversation`.
- **Correção & arquivos:** Criado `TucanoApp::shows_artifact_pane(&self)` (`self.panel_open && matches!(self.page, Page::Conversation)`) em `src/state.rs`, aplicado no layout em `src/ui/mod.rs` e garantida a troca automática para `Page::Conversation` ao abrir um arquivo em `open_file_in_editor`.
- **Prevenção / teste:** Teste unitário `artifact_pane_hidden_on_system_pages_and_restored_on_conversation` em `src/state.rs`.

### 10. Compressão de botões na topbar (~1152px) e linhas fantasma após `\r` no ConPTY
- **Data / Versão:** `2026-12-28` (pós-`v0.10.0`)
- **Sintoma:** Em janelas mais estreitas (~1152px com painel lateral em `520px`), os labels da topbar (`Painel`, `Visão Geral`, `Fork`) podiam quebrar verticalmente; no Terminal ConPTY, barras de progresso usando `\r` + `\x1b[K` deixavam caracteres antigos sobrando na linha.
- **Causa raiz:** Botões em `src/ui/topbar.rs` não definiam `text::Wrapping::None` nem truncamento adaptativo do breadcrumb; o parser CSI em `src/pty.rs` tratava apenas `m` (SGR), ignorando `K`, `G` e `2J`/`3J`.
- **Correção & arquivos:** Aplicado `Wrapping::None` + truncamento adaptativo em `src/ui/topbar.rs`; adicionado suporte a CSI `K`, `G` e `2J`/`3J` + `has_output()` em `src/pty.rs`.
- **Prevenção / teste:** Teste unitário `handles_erase_in_line_and_cursor_horizontal_absolute` em `src/pty.rs` e `scripts/verify.ps1`.

---

## Armadilhas Técnicas (Pitfalls) — Não Regredir

- **`CREATE_NO_WINDOW` (`0x0800_0000`) em subprocessos Windows:** ao criar subprocessos ocultos no Windows, aplicar `creation_flags(CREATE_NO_WINDOW)` sob `#[cfg(target_os = "windows")]` para evitar janelas de console piscando (usado em `src/worktree.rs` e `src/lsp.rs`; manter atenção nos subprocessos de `src/acp.rs` e `src/agy.rs`).
- **URIs `file:///` e framing LSP:** no Windows, caminhos precisam de conversão correta entre `Path` e URI em `src/lsp.rs` (`path_to_file_uri` / `file_uri_to_path`). O framing JSON-RPC do LSP usa `Content-Length` em **bytes** (`body.len()`), nunca em caracteres.
- **Retrocompatibilidade do `state.json`:** `src/storage.rs` persiste o formato `v2` mantendo leitura retrocompatível do legado `v0.6`; qualquer alteração de schema deve preservar essa migração.
- **Formato ACP de `mcpServers`:** no protocolo ACP (`agy acp --stdio`), `Stdio` é serializado sem `"type"` (`name`, `command`, `args`, `env: [{name, value}]`) e `HTTP` exige `"type": "http"` (`name`, `url`, `headers: [{name, value}]`), condicionado a `agentCapabilities.mcpCapabilities.http == true`. Não enviar `env`/`headers` como mapas JSON nem habilitar `http` sem checar `mcpCapabilities`.
- **Binário MCP stdio (`src/bin/tucano-mcp.rs`):** manter `tucano-mcp` como binário console separado (sem `windows_subsystem = "windows"`) para garantir stdin/stdout confiáveis no Windows, usando `std::io::{stdin, stdout}` (o `tokio` do projeto não ativa `io-std`) e comunicando-se com a janela aberta via `127.0.0.1` + token por sessão gravado em `%APPDATA%\Tucano\control.json`.
- **Testes de UI com escrita em disco (`src/state.rs`):** ao testar fluxos que gravam arquivos em `active_cwd()` (como criação de skills em `.agents/skills/...`), sempre apontar `app.projects[0].path` e `app.current_dir` para o `TestDir` temporário para não gravar no repositório real.
- **`ask_question` no `agy acp --stdio`:** o servidor emite `ask_question` via `session/update` (`tool_call` + `tool_call_update` com `rawInput.questions`/`args.questions`), envia fallback Markdown `- [1] ...` em `agent_message_chunk` e encerra imediatamente o turno com `stopReason: "end_turn"` (não usa `session/request_permission`). Portanto, `AcpEvent::TurnFinished` em `src/state/acp_handlers.rs` **não** deve limpar `rt.pending_questions` em `end_turn` (limpar apenas em erro/cancelamento) e deve pausar o despacho automático de `rt.queued_prompts` enquanto `rt.pending_questions.is_some()`.
- **Build sem warnings:** `scripts/verify.ps1` executa `cargo test` e `cargo build` com `RUSTFLAGS="-D warnings"`. Qualquer warning novo quebra a verificação.
- **`debug.log`:** processos de navegador (ex.: `dns_config_service_win.cc`) podem gerar `debug.log` na raiz; mantê-lo listado no `.gitignore` para não sujar commits.

---

## Modelo para Novos Registros

```markdown
### N. Título curto do bug
- **Data / Versão:** YYYY-MM-DD (`v0.x`)
- **Sintoma:** O que o usuário/teste observou.
- **Causa raiz:** Por que aconteceu tecnicamente.
- **Correção & arquivos:** O que foi alterado (ou `Em aberto` se ainda não corrigido) e em quais arquivos.
- **Prevenção / teste:** Teste unitário, verificação ou regra que evita regressão.
```
