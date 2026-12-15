# Этап 0 — preflight (отчёт)

Дата: 2026-12-15. Статус: **принят владельцем 2026-12-15.** Облачная часть проверена Claude; сведения о ПК — из диагностики владельца; WebView2, NVML и флаги runtime проверяются вручную перед своими этапами.

## Модель окружений (решение владельца от 2026-12-15)

| Окружение | Назначение | Что там происходит |
|---|---|---|
| Удалённый репозиторий `JmeTruffle/local-ai` + облачный Linux-контейнер Claude Code | разработка | код, `tsc`/lint/Vitest, `cargo fmt`/`clippy`/`test` (Linux-часть) |
| GitHub Actions `windows-latest` (предлагается, ADR 0001) | Windows build и тесты | `cargo clippy`/`test` на Windows, `tauri build`, артефакт установщика |
| ПК владельца Windows 11 | только диагностика и ручная приёмка | запуск готового артефакта; никакой установки toolchain не требуется |

Следствие: на ПК владельца **не нужны** Rust, MSVC Build Tools и новая версия Node. Нужны только WebView2 Runtime (предустановлен в Windows 11, проверить) и драйвер NVIDIA (для NVML на этапе 4).

## Подтверждено владельцем (источник: собственная диагностика владельца, не проверялось Claude)
Windows 11 x64; AMD Ryzen 7 7700; NVIDIA RTX 5060 8 GB; NVIDIA Driver 617.42; CUDA UMD 13.4; 16 GB DDR5; Kingston KC600 512 GB SATA SSD (диск Z:); Node.js 20.19.6; Python 3.13.1; Git 2.47.1; Bonsai 2.5 27B PTQ1_0 установлена и работает; PrismML llama.cpp CUDA 13.3; API `localhost:8080`, health status ok; генерация 47–54 tokens/s; рабочий контекст 16384.

## Что проверено фактически (Claude)

### Репозиторий
- `JmeTruffle/local-ai`: private, ветка по умолчанию `main`, коммитов нет (пустой).
- Добавлены (не закоммичены): `CLAUDE.md`, `START_PROMPT.md`, `.claude/rules/*.md` (8 файлов), `docs/PRODUCT_SPEC.md`, `docs/ROADMAP.md` — структура архива сохранена.

### Облачный контейнер разработки (команды выполнены)
| Команда | Результат |
|---|---|
| `node --version` | v22.23.5 |
| `npm --version` | 10.9.9 |
| `rustc --version` | 1.97.0 (2026-07-07) |
| `cargo --version` | 1.97.0 |
| `pnpm`/`yarn`/`bun` | 10.28.0 / 1.22.22 / 1.4.4 (не используются) |

Rust 1.97.0 ниже актуального stable 1.100.1, но выше MSRV `tauri` 2.13.1 (1.95). Для Linux-проверок Tauri в контейнере потребуются системные dev-пакеты WebKitGTK — ставятся только в контейнер, на этапе 1.

### Установка Bonsai (только чтение через доступ к папке, ничего не запускалось)
- Сборка: `bin\cuda\.llama_release` = `prism-b12368-cefef7c cuda-13.3`. Документ `BACKEND-SUPPORT.md` в установке указывает pin `prism-b12220-41c86f7` — установленный бинарник новее документации; флаги сверять только по `--help` этой сборки.
- `bin\cuda\llama-server.exe` — 10 752 байт, launcher; логика в `llama-server-impl.dll`. Адаптер должен проверять обе части, а не только `.exe`.
- Модели `models\bonsai25-gguf\27B\`: `Ternary-Bonsai-2.5-27B-PTQ1_0-mtp.gguf` (6 232 818 944 B), `...-PQ2_0-mtp.gguf` (7 492 338 944 B), `...-mmproj-Q8_0.gguf` (629 246 976 B). Итого ≈14.35 GB — совпадает с 14.4 GB из спецификации.
- `scripts\start_llama_server.ps1` (фактическое поведение по исходнику):
  - порт **8080 зашит**, host `127.0.0.1` (меняется только `BONSAI_HOST`);
  - перед стартом GET `http://localhost:8080/health`; если отвечает — выход с кодом 1;
  - модель по шаблону: на CUDA приоритет `*-PTQ1_0-mtp.gguf`;
  - контекст по умолчанию по RAM: при 16 GB (`Floor(Total/1GB)` = 15 или 16, ветка ≤23) → `-c 16384`, **не 8K**;
  - **MTP включён по умолчанию** на CUDA: `--spec-type draft-mtp --spec-draft-n-max 3 --spec-draft-p-min 0.1`;
  - итоговые аргументы для 27B: `-m <model> --host --port -ngl 99 -fa on -c <ctx> --temp 1.0 --top-p 0.95 --top-k 20 --min-p 0 --jinja --mmproj <mmproj> [--no-mmproj-offload при BONSAI_MMPROJ_CPU=1] [spec args] [--webui-config-file scripts\webui-config.json]`;
  - KV q4_0 только при `BONSAI_KV4=1`.
- `README.md` установки: llama-server по умолчанию может открыть 4 слота с общим KV; `-np 1` снижает VRAM (пользовательский отчёт 9.5 → 7.8 GB на 10 GB карте). Для профиля приложения кандидат `-np 1` — проверить на этапе 2.

### Конфликты с правилами, требующие решения на этапе 2
1. `performance.md` требует первый профиль «8K, NGL 99, vision CPU если нужен, MTP off», а штатный скрипт даёт 16K и MTP on. Приложение не будет вызывать скрипт; оно импортирует скрипт как «профиль владельца» (как есть) и создаст отдельный безопасный профиль 8K/MTP off. Оба не меняют установку.
2. Порт 8080 зашит в скрипте; managed-режим приложения передаёт `--port` сам, внешний сервер на 8080 не трогается.

### Версии зависимостей (проверено в npm registry / crates.io / nodejs Release schedule 2026-12-15)
См. `docs/STAGE1_PLAN.md`, раздел «Зависимости». Важное:
- Node 20 — **EOL с 2026-04-30**. Vitest 5.1.2 требует Node `^22.12 || ^24 || >=26`, jsdom 31.3.0 — `^22.22.2 || ^24.15 || >=26`. На ПК владельца Node 20.19.6 их не запустит — неважно при облачной разработке, но важно, если когда-нибудь собирать локально.
- TypeScript 7.0.2 вышел, но `typescript-eslint` 8.76.0 поддерживает `typescript >=4.8.4 <6.1.0` → используем **TypeScript 6.0.x**.
- `tauri` 2.13.1 (MSRV 1.95, edition 2024), `@tauri-apps/cli` 2.13.1, `@tauri-apps/api` 2.13.0.
- Официальные prerequisites Tauri для Windows: MSVC Build Tools с «Desktop development with C++», WebView2 (предустановлен с Windows 10 1803), `rustup default stable-msvc`; VBSCRIPT нужен только для MSI. Источник: https://v2.tauri.app/start/prerequisites

## Не проверено Claude (не блокирует этап 1)
Remote Control не используется. Пункты ниже не помечаются проверенными; WebView2, NVML и флаги runtime владелец проверит вручную перед соответствующими этапами:
- версия Windows/build, WebView2 Runtime;
- свободное место C:/D:/Z:, тип дисков;
- RAM/pagefile, драйвер NVIDIA, видимая VRAM, наличие `nvml.dll`;
- слушает ли кто-то порт 8080, ответ `/health`, `/v1/models`, `/props`, `/slots`, `/metrics`;
- `llama-server --version` и полный `--help` (нужен для этапа 2: `--api-key`, `--metrics`, `--slots`, `-np`, `--reasoning-format`, `--spec-type`, `--no-mmproj-offload`, `--cache-type-k`);
- содержимое `scripts\webui-config.json` (подключает MCP-серверы во встроенный web UI — приложение этот флаг передавать не будет).

Скрипт `scripts/windows-preflight.ps1` собирает всё это только на чтение. Проверен в контейнере: парсер PowerShell 7.5.4 — 0 ошибок; прогон на Linux — ветки без Windows-командлетов корректно печатают ошибку и продолжают. **На Windows не запускался.**
Запуск владельцем (политика выполнения меняется только для этого процесса):
```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\windows-preflight.ps1 > preflight.txt
```
