$ErrorActionPreference = 'Stop'

Write-Host "[1/5] Verificando logos obrigatorias..."
$logos = Get-ChildItem -Path "." -Filter "tucano-logo-*" -File
if ($logos.Count -lt 12) {
    Write-Error "Esperadas 12 logos tucano-logo-*, encontradas $($logos.Count)"
    exit 1
}

Write-Host "[2/5] Verificando ausencia de glifos tofu em src/ui/..."
$forbidden = '[\u25EB\u2315\u25F7\u2756\u25A4\u2600\u263E\u2726\u2304\u2699\u2714\u2715]'
$hits = Get-ChildItem -Path "src/ui" -Filter "*.rs" | Select-String -Pattern $forbidden
if ($hits) {
    $hits | ForEach-Object { Write-Host $_.ToString() }
    Write-Error "Glifos Unicode propensos a tofu encontrados em src/ui/. Use src/ui/icons.rs."
    exit 1
}

Write-Host "[3/5] Executando cargo test..."
# Usa CARGO_ENCODED_RUSTFLAGS para preservar target-feature=+crt-static de .cargo/config.toml
# junto com -D warnings (evitando que RUSTFLAGS sobrescreva o CRT estatico no MSVC).
Remove-Item Env:RUSTFLAGS -ErrorAction SilentlyContinue
$sep = [char]0x1f
$hostLine = rustc -vV | Select-String '^host:\s+(\S+)'
$rustcHost = if ($hostLine) { $hostLine.Matches.Groups[1].Value } else { '' }
if ($rustcHost -eq 'x86_64-pc-windows-msvc') {
    $env:CARGO_ENCODED_RUSTFLAGS = (@('-C', 'target-feature=+crt-static', '-D', 'warnings') -join $sep)
} else {
    $env:CARGO_ENCODED_RUSTFLAGS = (@('-D', 'warnings') -join $sep)
}
$ErrorActionPreference = 'Continue'
cargo test --quiet
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "[4/5] Executando cargo build..."
cargo build --quiet
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "[5/5] Executando cargo clippy..."
cargo clippy --all-targets -- -D warnings
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "VERIFY_OK: logos=$($logos.Count), zero glifos proibidos, cargo test, build & clippy sem warnings."
