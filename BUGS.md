# BUGS & ARMADILHAS — Tucano

> **Regra de uso (obrigatória para agentes):**
> Leia este arquivo **antes** de alterar qualquer código. Sempre que encontrar um bug, corrigir uma falha ou descobrir uma armadilha técnica, atualize a seção correspondente antes de concluir a tarefa.

---

## Bugs Conhecidos / Em Aberto

No momento não há bugs abertos catalogados. Quando um novo problema for identificado e não for corrigido no mesmo turno, registre-o aqui usando o modelo no final do arquivo.

---

## Bugs Corrigidos & Causa Raiz

### 17. Botões `pill_tab` da topbar com texto/ícone colados no topo
- **Data / Versão:** `2026-12-29` (`v0.15.3` → `v0.15.4`)
- **Sintoma:** Na topbar (`Fork`, `Frota`, `Visão Geral`, `Abrir painel`), o ícone e o texto ficavam colados na borda superior da pílula de `26px`, fazendo o botão do tema (`theme_btn`, que já usava `icon_box` centralizado) parecer "caído" para baixo.
- **Causa raiz:** No `iced 0.13`, `button(content).height(26).padding([0, 8])` **não** centraliza verticalmente o `content` — ele ancora em `y = 0` quando há altura fixa. Além disso, o botão fechar do painel em `src/ui/artifact_pane.rs:41` somava `.padding([5, 6])` sobre `icon_box(..., 24.0)`.
- **Correção & arquivos:** Extraído `topbar_pill_btn` em `src/ui/topbar.rs` envolvendo o `row!` em `container(...).height(Length::Fill).align_y(Alignment::Center)`, e alterado `.padding([5, 6])` para `.padding(0)` no botão fechar de `src/ui/artifact_pane.rs`.
- **Prevenção / teste:** Validado com `powershell -ExecutionPolicy Bypass -File scripts/verify.ps1`. Sempre que um `button` tiver `.height(...)` fixo no `iced`, envolver seu conteúdo em `container(...).height(Length::Fill).align_y(Alignment::Center)`.

### 16. Ícones desalinhados (+2.5px na rail), stroke herdado no `SVG_PALETTE` e tamanhos fracionários
- **Data / Versão:** `2026-12-29` (pós-`v0.15.0`)
- **Sintoma:** Ícones da barra lateral esquerda (Activity Rail) pareciam deslocados para a direita; o ícone de paleta exibia pontos deformados/grossos; o ícone de grade parecia torto; e ícones pequenos em `topbar.rs`, `sidebar.rs`, `chat.rs`, `artifact_pane.rs`, `editor.rs` e `plugins.rs` pareciam borrados ou desproporcionais.
- **Causa raiz:** (a) Em `src/ui/rail.rs`, o indicador lateral de `2px` + `spacing(3)` dentro do `row!` empurrava o botão `30×30` `+2.5px` para fora do eixo central de `40px`; (b) em `src/ui/icons.rs`, os SVGs misturavam `stroke-width` `1.9`/`2`/`2.2`, `SVG_PALETTE` não definia `stroke="none"` nos `<circle r=".5">` (herdando `stroke-width="1.9"`), `SVG_GRID` usava `6.5×6.5` rotacionado, `SVG_ACTION_SQUARE` era um `square-pen` e `rail.rs` usava `Icon::Crosshair` para alternar o painel direito; (c) 15 tamanhos distintos (vários `.5` e `< 12px`) causavam anti-aliasing borrado no `resvg`/`iced`.
- **Correção & arquivos:** Padronizados todos os SVGs para `width="24" height="24"` e `stroke-width="2"` + `ContentFit::Contain` + `icon_box` + constantes `SIZE_XS..SIZE_XL` em `src/ui/icons.rs`; `rail.rs` migrado para `stack!` com botão exatamente centralizado em `40px` e `Icon::PanelRight`; eliminados todos os tamanhos `.5` e `< 12px` e centralizados botões *icon-only* em `topbar.rs`, `sidebar.rs`, `chat.rs`, `artifact_pane.rs`, `editor.rs`, `plugins.rs`, `fleet.rs`, `mod.rs` e `pages.rs`.
- **Prevenção / teste:** Auditoria `Select-String` sem ocorrências `.5` ou `< 12px` em chamadas `icon(...)` e `powershell -ExecutionPolicy Bypass -File scripts/verify.ps1`.

### 15. Duplicação de resposta do agente, excesso de bordas laranja e corte na `status_bar`
- **Data / Versão:** `2026-12-29` (pós-`v0.15.0`)
- **Sintoma:** (a) Na conversa `239` (msg `243`, vista via `tucano_get_messages`), a resposta completa do agente aparecia concatenada duas vezes seguidas; (b) na barra inferior `status_bar`, `"Conta Google"` sofria corte na direita (`Conta Googl`) e aparecia duplicada abaixo do compositor; (c) o bloco `Atenção & Ativos` da sidebar e o card de permissão do chat usavam contorno sólido `p.accent` (laranja forte) em vez da linguagem *Quiet Frame*; (d) `theme_btn` na topbar não compartilhava `height(26)`/`pill_tab` com os demais botões.
- **Causa raiz:** (a) `AcpEvent::TextDelta` fazia `msg.text.push_str(&text)` sem proteção contra replay de chunk completo; (b) `status_bar` não isolava o container esquerdo flexível com `clip(true)` nem aplicava `Wrapping::None`; (c) bordas `p.accent` remanescentes em `src/ui/sidebar.rs` e `src/ui/chat.rs`; (d) `theme_btn` usava `selector_btn(p)`.
- **Correção & arquivos:** Criado `append_text_delta_dedup` em `src/state/acp_handlers.rs` (com teste `acp_text_delta_dedup_prevents_replayed_full_response` em `src/state/tests.rs`); `status_bar` com `Wrapping::None` e `clip(true)` no grupo esquerdo em `src/ui/mod.rs`; removida duplicação de `"Conta Google"` em `src/ui/chat.rs`; bordas neutras em `src/ui/sidebar.rs` e `src/ui/chat.rs` + padding inferior extra quando `pending_questions` está ativo; `theme_btn` padronizado com `height(26)` e `pill_tab` em `src/ui/topbar.rs`.
- **Prevenção / teste:** Validado com `powershell -ExecutionPolicy Bypass -File scripts/verify.ps1`.

### 11. Falha de CI/Release (`v0.12.0`–`v0.14.0`) nos testes `ask_question_bar_*`
- **Data / Versão:** `2026-12-29` (`v0.14.0`)
- **Sintoma:** Os workflows `CI` e `Release` no GitHub Actions falharam em `scripts/verify.ps1` com `ask_question_bar_survives_turn_finished_and_submits_answers` e `ask_question_bar_pauses_queue_and_clears_on_manual_prompt_or_escape` falhando, impedindo a publicação de releases após `v0.11.0`.
- **Causa raiz:** Os dois testes não definiam `app.agy_available = true;`. Em máquinas com `agy` instalado o teste passava, mas no runner `windows-latest` (sem `agy`), `dispatch_prompt_for_conv` retornava cedo em `if !self.agy_available` antes de enviar `AcpCommand::SendPrompt` e limpar `pending_questions`.
- **Correção & arquivos:** Adicionado `app.agy_available = true;` em ambos os testes em `src/state/tests.rs`.
- **Prevenção / teste:** Validado com `cargo test ask_question_bar` e novo push da tag `v0.14.0` para disparar o workflow `Release`.

### 1. Glifos quebrados (tofu `□`) na UI no Windows
- **Versão / Origem:** `v0.2`
- **Sintoma:** Ícones em Unicode exótico apareciam como caixas `□` na fonte padrão do Windows.
- **Causa raiz:** A fonte de sistema utilizada pelo `iced` no Windows não possui cobertura para símbolos Unicode exóticos.
- **Correção & arquivos:** Substituídos os glifos proibidos por ícones vetoriais SVG em `src/ui/icons.rs`.
- **Prevenção / teste:** `scripts/verify.ps1` (etapa `[2/5]`) bloqueia a lista de glifos proibidos em `src/ui/*.rs`.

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

### 11. Panic UTF-8 em comandos `/plan` com texto multibyte
- **Data / Versão:** `2026-12-28` (Wave 1)
- **Sintoma:** Enviar prompts iniciados com caracteres multibyte (ex.: `çãé`, `ééé`, `🚀abc`) no fluxo de `/plan` podia causar panic por fatiamento inválido de bytes.
- **Causa raiz:** `raw_prompt[..5].eq_ignore_ascii_case("/plan")` fatiava a `str` no índice de byte `5` sem validar fronteira de caractere UTF-8 em `src/state/chat.rs`.
- **Correção & arquivos:** Substituído por checagem segura `raw_prompt.get(..5).is_some_and(...)` e validação ASCII de whitespace no byte seguinte em `src/state/chat.rs`.
- **Prevenção / teste:** Testes unitários em `src/state/tests.rs` cobrindo prompts PT-BR e emoji em `dispatch_prompt_for_conv`.

### 12. Risco de OOM via CSI `'G'` no Terminal ConPTY
- **Data / Versão:** `2026-12-28` (Wave 1)
- **Sintoma:** Uma sequência ANSI maliciosa ou anômala como `\x1b[999999999Gx` podia forçar o crescimento ilimitado de `cur_line` e esgotar memória; sessões encerradas permaneciam no mapa `sessions`.
- **Causa raiz:** `cursor_col` aceito de CSI `'G'` e o preenchimento de espaços em `put_printable` não tinham limite superior em `src/pty.rs`.
- **Correção & arquivos:** Adicionado `MAX_COLS = 4096` com clamp de `cursor_col` e do crescimento de `cur_line`, além da remoção de `PtySessionHandle` encerrados em `pty_stream` (`src/pty.rs`).
- **Prevenção / teste:** Teste unitário em `src/pty.rs` validando que `\x1b[999999999Gx` mantém `cur_line.len() <= MAX_COLS`.

### 13. Risco de OOM/panic por `Content-Length`/headers ilimitados e corrupção UTF-16 no Rename LSP
- **Data / Versão:** `2026-12-28` (Wave 1)
- **Sintoma:** Respostas LSP com `Content-Length` gigante ou headers sem limite podiam causar OOM; `WorkspaceEdit`/Rename em linhas com emojis/pares substitutos UTF-16 deslocava edições; `ShutdownAll` matava o servidor sem handshake LSP.
- **Causa raiz:** `read_lsp_message` alocava buffer diretamente do `Content-Length` sem teto de bytes/linhas; `pos_to_byte` em `apply_lsp_text_edits` contava `.chars()` em vez de unidades UTF-16 (`ch.len_utf16()`); edições sobrepostas não eram validadas (`src/lsp.rs`).
- **Correção & arquivos:** Imposto `MAX_LSP_CONTENT_LENGTH` (`16 MiB`) + limites de quantidade/tamanho de headers, conversão UTF-16 via `len_utf16()`, validação contra edições sobrepostas, clamp seguro `u32` e envio de `shutdown`+`exit` antes de matar o processo em `src/lsp.rs`.
- **Prevenção / teste:** Testes unitários em `src/lsp.rs` cobrindo rejeição de `Content-Length` excessivo, Rename em linha com emoji `🦀` e edições sobrepostas.

### 14. OOM pré-autenticação e ausência de CSPRNG/cleanup no servidor RPC local (`control.rs` / `tucano-mcp.rs`)
- **Data / Versão:** `2026-12-28` (Wave 1)
- **Sintoma:** Linhas JSON-RPC ilimitadas podiam consumir RAM antes da autenticação; conexões concorrentes não tinham teto; o token de sessão não usava CSPRNG do SO e `control.json` podia sobrar após shutdown.
- **Causa raiz:** Uso de `BufReader::lines()` / `stdin.lock().lines()` sem limite, sem `Semaphore`/timeout de ociosidade, escrita não isolada de `control.json` e ausência de guarda `Drop` em `src/control.rs` e `src/bin/tucano-mcp.rs`.
- **Correção & arquivos:** Introduzido leitor limitado (`MAX_RPC_LINE = 1 MiB`), `Semaphore` (`16` conexões), canal limitado, timeout de ociosidade (`30s`), geração de token via `BCryptGenRandom` (Windows) / `/dev/urandom` (Unix), temp file `control.<pid>.tmp` e remoção segura de `control.json` no `Drop` (`src/control.rs`, `src/bin/tucano-mcp.rs`).
- **Prevenção / teste:** Testes unitários cobrindo rejeição de linhas RPC acima de `MAX_RPC_LINE`.

### 15. Frames WebSocket CDP fragmentados descartados, máscara fixa e `user_data_dir`/Chromium órfãos
- **Data / Versão:** `2026-12-28` (Wave 1)
- **Sintoma:** Capturas CDP grandes fragmentadas (`FIN=0` + `opcode 0x0`) eram perdidas; `encode_ws_text_frame` reutilizava máscara fixa; timeouts de rede podiam travar; `mylocalhost.com` era classificado como HTTP local; diretórios temporários/processos Chromium ficavam órfãos.
- **Causa raiz:** Leitor WebSocket em `src/browser.rs` ignorava continuação/Ping-Pong e não validava `MAX_WS_FRAME_BYTES`/`HTTP/1.1 101`; faltava `Drop` guard para `user_data_dir`, `wait()` após `kill()` e espera real por `Page.loadEventFired`.
- **Correção & arquivos:** Adicionado `MAX_WS_FRAME_BYTES` (`32 MiB`), remontagem de frames fragmentados, resposta `Ping`/`Pong`, máscara aleatória por frame (RFC 6455), timeouts de `5s`, validação estrita de `HTTP/1.1 101`, `flush()`, `Drop` guard + `wait()`, espera por `Page.loadEventFired` (com fallback) e correção de `normalize_url` em `src/browser.rs`.
- **Prevenção / teste:** Testes unitários em `src/browser.rs` cobrindo frame fragmentado, rejeição > `MAX_WS_FRAME_BYTES` e `normalize_url("mylocalhost.com")`.

### 16. Ausência de tree-kill (Job Objects) e `kill_on_drop` no ACP + corrida ao remover worktree
- **Data / Versão:** `2026-12-28` (Wave 2)
- **Sintoma:** Processos filhos spawnados por ACP/LSP/PTY/navegador podiam permanecer vivos após fechamento ou cancelamento; remover um worktree enquanto subprocessos ainda mantinham handles abertos causava falhas/corrida.
- **Causa raiz:** Subprocessos não eram associados a um Windows Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`), faltava `kill_on_drop(true)` nos comandos do `src/acp.rs` e teardown ordenado antes de remover worktrees em `src/worktree.rs`.
- **Correção & arquivos:** Criado `src/process_host.rs` (Job Objects Windows, helper `CREATE_NO_WINDOW` e ring buffer de stderr); aplicado `kill_on_drop(true)` e ciclo endurecido em `src/acp.rs`; integrados hooks de `ProcessGuard` em `src/lsp.rs`, `src/pty.rs` e `src/browser.rs`; endurecido ciclo de remoção/reconciliação em `src/worktree.rs`.
- **Prevenção / teste:** Linkagem validada sob `+crt-static` e testes unitários em `src/process_host.rs`, `src/acp.rs` e `src/worktree.rs`.

### 17. Risco de perda do `state.json` sem `.bak` pré-escrita e segredos MCP em texto claro
- **Data / Versão:** `2026-12-28` (Wave 1)
- **Sintoma:** Uma falha no meio da substituição de `state.json` ou corrupção do arquivo podia descartar o estado salvo sem cópia íntegra anterior; `env` e `headers` de servidores MCP eram gravados em texto claro.
- **Causa raiz:** `src/storage.rs` não gerava backup `state.json.bak` antes da troca nem usava temp file único por PID/timestamp, e `load_or_backup_state` não tentava o `.bak` antes de cair em estado vazio; `src/mcp.rs` persistia valores sensíveis sem criptografia do SO.
- **Correção & arquivos:** Backup pré-escrita para `state.json.bak`, temp file único (`<state>.<pid>.<nanos>.tmp`), fallback automático de leitura para `.bak` e aviso de status em erro de escrita (`src/storage.rs`, `src/state/helpers.rs`, `src/state/mod.rs`); proteção nativa Windows DPAPI (`dpapi:<base64>`) para `env`/`headers` MCP com leitura retrocompatível de plaintext e resiliência se a descriptografia falhar (`src/mcp.rs`).
- **Prevenção / teste:** Testes unitários de `.bak`, recuperação `.corrupt`, roundtrip DPAPI e migração de plaintext em `src/storage.rs`, `src/mcp.rs` e `src/state/tests.rs`.

### 18. Sequestro do compositor por Cron/RPC e `open_file` sem restrição de workspace
- **Data / Versão:** `2026-12-28` (Wave 1)
- **Sintoma:** Disparar uma tarefa agendada (Cron) ou o RPC `send_prompt` sobrescrevia rascunho/anexos do usuário no compositor; `open_project` não persistia imediatamente e `open_file` via RPC permitia abrir qualquer caminho do disco.
- **Causa raiz:** `trigger_scheduled_task` (`src/state/mod.rs`) e `"send_prompt"` (`src/state/control.rs`) escreviam em `composer_input`/`composer_images`/`composer_mentions`; `"open_file"` não canonicalizava nem checava pertencimento a um projeto/worktree registrado.
- **Correção & arquivos:** Despacho direto para a conversa-alvo sem tocar no compositor global, aplicação de `task.mode` sem clobber, persistência única e `last_status = "Disparado"` somente se o envio iniciar; `persist_state()` em `"open_project"` e validação canonicalizada de raiz de workspace em `"open_file"` (`src/state/mod.rs`, `src/state/control.rs`).
- **Prevenção / teste:** Testes unitários em `src/state/tests.rs` cobrindo preservação do compositor em Cron/RPC e rejeição de `open_file` fora do workspace.

### 19. Divergência `/MD` vs. `/MT` em `scripts/verify.ps1`, omissão de `tucano-mcp.exe` no Release e `expect` em `main.rs`
- **Data / Versão:** `2026-12-28` (Wave 1)
- **Sintoma:** `verify.ps1` rodava testes/build com CRT dinâmico (`/MD`) enquanto o release usava CRT estático (`/MT`); o workflow de release omitia `tucano-mcp.exe` e seus hashes; `cargo run` era ambíguo com 2 binários; `src/main.rs` dava panic via `expect` se o runtime Tokio falhasse.
- **Causa raiz:** `$env:RUSTFLAGS = "-D warnings"` sobrescrevia totalmente o `target-feature=+crt-static` de `.cargo/config.toml`; `.github/workflows/release.yml` publicava apenas `tucano.exe`; faltavam `default-run = "tucano"` e feature explícita `"rt-multi-thread"` em `Cargo.toml`.
- **Correção & arquivos:** `scripts/verify.ps1` passou a usar `CARGO_ENCODED_RUSTFLAGS` preservando `+crt-static` com `-D warnings` (e agora executa `clippy -D warnings` na etapa `[5/5]`); `Cargo.toml`, `.github/workflows/ci.yml`, `.github/workflows/release.yml` e `src/main.rs` atualizados (`tucano-mcp.exe` + SHA-256 no release, `default-run`, erro limpo com código `1` no `main.rs`).
- **Prevenção / teste:** Execução completa de `scripts/verify.ps1` validando `+crt-static` + `-D warnings` + `clippy`.

### 20. Parser Cron (`a/n`, DOM+DOW `OR`, ano bissexto `29/02`) e `;` corrompido em `mcp.rs::parse_kv_lines`
- **Data / Versão:** `2026-12-28` (Wave 1)
- **Sintoma:** Expressões Cron como `5/15`, restrição simultânea de DOM e DOW e `0 0 29 2 *` calculavam próximas execuções erradas ou falhavam; valores MCP contendo `;` (como `Cookie: a=1; b=2` ou `PATH`) eram quebrados ao parsear; URLs sem host ou com `\r`/`\n` passavam na validação.
- **Causa raiz:** `parse_field` em `src/scheduler.rs` não suportava `a/n`, `matches_naive` aplicava `&&` em vez de `||` (padrão POSIX/Vixie) quando DOM e DOW são ambos restritos e o horizonte era de `366` dias; `parse_kv_lines`/`format_kv_lines` em `src/mcp.rs` dividiam por `;` em vez de quebras de linha.
- **Correção & arquivos:** Suporte a `a/n`, semântica `dom_ok || dow_ok` e horizonte de `4 * 366` dias em `src/scheduler.rs`; separação por newline preservando `;` e validação reforçada contra `\r`/`\n`/URLs sem host em `src/mcp.rs`.
- **Prevenção / teste:** Testes unitários em `src/scheduler.rs` (`5/15`, DOM+DOW `OR`, `0 0 29 2 *`) e em `src/mcp.rs` (preservação de `;`).

### 21. Permissões/perguntas órfãs roteadas à conversa ativa, leaks de abas PTY/LSP e `New`/`Fork` presos ao worktree anterior
- **Data / Versão:** `2026-12-28` (Wave 2)
- **Sintoma:** Eventos ACP de permissão/pergunta sem conversa válida podiam vazar para a conversa ativa; fechar/remover worktree deixava abas PTY `cwd#*` e diagnósticos LSP órfãos; ações `New`/`Fork` podiam continuar apontando para o worktree anterior.
- **Causa raiz:** Roteamento permissivo em `src/state/acp_handlers.rs` e ausência de limpeza acoplada de abas PTY/diagnósticos LSP e refresh unificado de contexto em `src/state/mod.rs` / `src/state/editor.rs`.
- **Correção & arquivos:** Isolados eventos ACP órfãos, adicionado teardown completo de abas PTY/diagnósticos LSP ao remover worktree, unificado o refresh de `New`/`Fork` e reforçado timeout de cancelamento (`src/state/acp_handlers.rs`, `src/state/editor.rs`, `src/state/mod.rs`).
- **Prevenção / teste:** Novos testes unitários de ciclo de vida em `src/state/tests.rs`.

### 22. Re-parse de Markdown por frame, `editor_find_matches()` em `view()`, clone duplo `visible_lines()` no PTY, atalhos globais sem popup e corrida `select!` em teste LSP
- **Data / Versão:** `2026-12-28` (Wave 3)
- **Sintoma:** Ticks de animação (`ActivityPulseTick`) e digitação re-parseavam todo o Markdown de cada mensagem e recalculavam `editor_find_matches()` em `view()`; o Terminal clonava `VecDeque` completo duas vezes por frame via `visible_lines()`; `Tab`/`ArrowUp`/`ArrowDown` eram interceptados globalmente mesmo sem popup aberto; `lsp_pre_init_drain_failure_exits_loop_immediately` falhava intermitentemente.
- **Causa raiz:** Ausência de cache AST no Markdown, falta de cache para matches de busca e de slice emprestado `tail_lines()` no PTY, subscrição de teclado sem escopo de popup e corrida de `tokio::select!` entre `Cursor` em memória (pronto imediatamente) e `cmd_rx` (`DidOpen`) no teste de `src/lsp.rs`.
- **Correção & arquivos:** Cache thread-local `MD_CACHE` (`MD_CACHE_CAP = 256`) em `src/ui/markdown.rs`; `editor_find_matches_cached()` em `src/state/editor.rs` e `src/ui/editor.rs`; `tail_lines(limit)` em `src/pty.rs` e `src/ui/artifact_pane.rs`; interceptação de `Tab`/`ArrowUp`/`ArrowDown` restrita a popups abertos + IDs de foco automático (`quick_open_input_id`, `editor_find_input_id`, `lsp_rename_input_id`) em `src/state/mod.rs`, `src/ui/mod.rs`, `src/ui/editor.rs`; `DelayedReader` determinístico em `src/lsp.rs`; e remoção de todos os warnings de `clippy` (incluindo `Box<PersistedState>` em `PersistJob`).
- **Prevenção / teste:** Teste `lsp_pre_init_drain_failure_exits_loop_immediately` aprovado **5/5** vezes; cache Markdown coberto por teste de teto `MD_CACHE_CAP`; `cargo clippy --all-targets -- -D warnings` com **0 warnings**.

---

## Armadilhas Técnicas (Pitfalls) — Não Regredir

- **`CREATE_NO_WINDOW` (`0x0800_0000`) em subprocessos Windows:** ao criar subprocessos ocultos no Windows, aplicar `creation_flags(CREATE_NO_WINDOW)` sob `#[cfg(target_os = "windows")]` para evitar janelas de console piscando (usado em `src/worktree.rs` e `src/lsp.rs`; manter atenção nos subprocessos de `src/acp.rs` e `src/agy.rs`).
- **URIs `file:///` e framing LSP:** no Windows, caminhos precisam de conversão correta entre `Path` e URI em `src/lsp.rs` (`path_to_file_uri` / `file_uri_to_path`). O framing JSON-RPC do LSP usa `Content-Length` em **bytes** (`body.len()`), nunca em caracteres.
- **Retrocompatibilidade do `state.json`:** `src/storage.rs` persiste o formato `v2` mantendo leitura retrocompatível do legado `v0.6`; qualquer alteração de schema deve preservar essa migração.
- **Formato ACP de `mcpServers`:** no protocolo ACP (`agy acp --stdio`), `Stdio` é serializado sem `"type"` (`name`, `command`, `args`, `env: [{name, value}]`) e `HTTP` exige `"type": "http"` (`name`, `url`, `headers: [{name, value}]`), condicionado a `agentCapabilities.mcpCapabilities.http == true`. Não enviar `env`/`headers` como mapas JSON nem habilitar `http` sem checar `mcpCapabilities`.
- **Binário MCP stdio (`src/bin/tucano-mcp.rs`):** manter `tucano-mcp` como binário console separado (sem `windows_subsystem = "windows"`) para garantir stdin/stdout confiáveis no Windows, usando `std::io::{stdin, stdout}` (o `tokio` do projeto não ativa `io-std`) e comunicando-se com a janela aberta via `127.0.0.1` + token por sessão gravado em `%APPDATA%\Tucano\control.json`.
- **Testes de UI com escrita em disco (`src/state.rs`):** ao testar fluxos que gravam arquivos em `active_cwd()` (como criação de skills em `.agents/skills/...`), sempre apontar `app.projects[0].path` e `app.current_dir` para o `TestDir` temporário para não gravar no repositório real.
- **`ask_question` no `agy acp --stdio`:** o servidor emite `ask_question` via `session/update` (`tool_call` + `tool_call_update` com `rawInput.questions`/`args.questions`), envia fallback Markdown `- [1] ...` em `agent_message_chunk` e encerra imediatamente o turno com `stopReason: "end_turn"` (não usa `session/request_permission`). Portanto, `AcpEvent::TurnFinished` em `src/state/acp_handlers.rs` **não** deve limpar `rt.pending_questions` em `end_turn` (limpar apenas em erro/cancelamento) e deve pausar o despacho automático de `rt.queued_prompts` enquanto `rt.pending_questions.is_some()`.
- **Build sem warnings:** `scripts/verify.ps1` executa `cargo test`, `cargo build` e `cargo clippy --all-targets -- -D warnings` (`[5/5]`) usando `CARGO_ENCODED_RUSTFLAGS` com `-D warnings` (preservando `+crt-static` no MSVC). Qualquer warning novo quebra a verificação.
- **`CARGO_ENCODED_RUSTFLAGS` preservando `+crt-static`:** nunca definir `$env:RUSTFLAGS = "-D warnings"` em scripts Windows/MSVC, pois isso sobrescreve `.cargo/config.toml` e troca silenciosamente `/MT` por `/MD`. Sempre combinar flags via `CARGO_ENCODED_RUSTFLAGS` separadas por `0x1f` (`-C`, `target-feature=+crt-static`, `-D`, `warnings`).
- **DPAPI (`dpapi:<base64>` via `crypt32.dll` + migração plaintext):** em `src/mcp.rs`, valores sensíveis de `env`/`headers` são criptografados com `CryptProtectData` e prefixo `dpapi:`. Ao carregar, valores sem prefixo permanecem legíveis (migração transparente no próximo save) e falhas de descriptografia (ex.: outro perfil Windows) não devem abortar o carregamento do `state.json`.
- **Windows Job Objects (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`):** `src/process_host.rs` associa subprocessos a um Job Object para garantir tree-kill determinístico no Windows mesmo com processos filhos netos (e linka `kernel32.dll` normalmente sob `+crt-static`).
- **JSONL incremental (`<state_dir>/conversations/<id>.jsonl` com `storage_mode: "jsonl"`):** `src/storage.rs` mantém o `state.json` enxuto gravando o histórico de mensagens e `WorkLog` por conversa em JSONL incremental. Preservar sempre a migração automática do formato legado `v2` (mensagens inline) e `v0.6`.
- **`DelayedReader` para testes determinísticos de `select!`:** ao testar corrida entre um `Cursor` em memória e um canal `mpsc` pré-populado dentro de `tokio::select!`, envolva o `Cursor` em um `AsyncRead` que devolve `Poll::Pending` uma vez (`wake_by_ref()`) para garantir ordem determinística sem `sleep` nem flakiness (padrão usado em `src/lsp.rs`).
- **`debug.log`:** processos de navegador (ex.: `dns_config_service_win.cc`) podem gerar `debug.log` na raiz; mantê-lo listado no `.gitignore` para não sujar commits.
- **Lock do OneDrive em `target/` no Windows (`LNK1104` / `os error 5`):** quando o repositório está sob OneDrive, a sincronização pode travar `.rlib` em `target/debug/build/`. Ao executar `scripts/verify.ps1` localmente sob lock do OneDrive, usar `$env:CARGO_TARGET_DIR = "$env:LOCALAPPDATA\Tucano-verify-target"` evita falhas de linker e acelera builds incrementais.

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
