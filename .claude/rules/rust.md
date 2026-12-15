---
paths:
  - "src-tauri/**"
  - "**/*.rs"
---
# Rust / Tauri

- Stable Rust MSVC x64; зафиксируй совместимый toolchain и Cargo.lock. Не выбирать nightly без необходимости. Rust edition из поддерживаемого scaffold.
- Идиоматичный Rust, ownership вместо лишних clone/Arc; компактные функции, snake_case, типы вместо строковых флагов. `Result` и предметные ошибки (`thiserror` при необходимости). `unwrap`, `expect`, `panic!` запрещены на путях пользовательского ввода/IO; в тестах допустимы. Не глотать ошибки.
- Async Tokio, никаких blocking IO, долгих вычислений или синхронного ожидания на UI/async worker. Для блокирующих API — выделенная задача или `spawn_blocking` с лимитом. Не держать mutex через await без обоснования. Отменять spawned tasks, ограничивать каналы и очередь.
- Процессы через `Command` с отдельными проверенными аргументами; не склеивать shell-строки. Для Windows использовать корректные Unicode paths и quoting, cwd, environment; не полагаться на PowerShell profile. Не использовать `taskkill /IM`.
- Одновременно читать stdout/stderr, ограничивать длину строки, буфер и размер файлов логов; не блокировать дочерний процесс. Сигнал остановки → grace timeout → принудительное завершение только owned tree. Проверять exit status.
- Windows API/NVML обернуть узким адаптером. `unsafe` только когда невозможно избежать, локально, с `SAFETY`-обоснованием и проверками lifetime/handle. RAII для handle. Недоступные данные — `None` с причиной, не ноль.
- Serde DTO, строгая валидация границ, понятные коды ошибок. Не пересылать секреты или stack trace в UI. HTTP клиент переиспользовать, ограничивать body/stream, connect/read timeouts учитывать длительную генерацию, отменять запросы.
- SQLite операции вне UI thread; миграции тестировать на существующих данных. Приватные данные не отправлять в tracing. Никаких лишних глобальных mutable singleton.
- `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` (из src-tauri). Не отключать lint ради зелёного статуса.
