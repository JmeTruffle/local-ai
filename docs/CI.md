# CI/CD

Три уровня проверок и отдельный релиз. Цель — не повторять дорогие операции без нужды; ни одна проверка безопасности не отключена. Решение владельца 2026-12-16 (оптимизация CI/CD).

| Уровень | Workflow | Когда | Что |
| --- | --- | --- | --- |
| Fast CI | `ci.yml` | push в `main`, каждый PR (кроме только документации) | Linux: typecheck, ESLint, Prettier, Vitest, Vite build; Rust fmt, clippy, тесты; `verify-update`; dry run релизного конвейера |
| Windows Check | `windows-check.yml` | PR и push в `main` с изменениями `src-tauri/` (кроме `*.md`), `rust-toolchain.toml`; вручную | Windows: clippy и тесты Rust (`--features fake-server`) |
| Full Windows Build | `windows-build.yml` | метка `windows-build` на PR, вручную; перед релизом | build-job `release.yml` теми же скриптами, NSIS, сценарии установки/обновления/удаления, rehearsal цепочки релиза |
| Release | `release.yml` | только вручную владельцем | без изменений: build → sign → verify → draft → check-draft, без кешей |

## Fast CI
- Job `changes` (`scripts/ci/changed-areas.mjs`) читает список файлов PR через GitHub API (`pull-requests: read`) и включает только нужные jobs:
  - `frontend` — всё, что проверяют TypeScript, ESLint, Prettier и Vitest (в том числе workflows и скрипты), плюс файлы с версией (`CHANGELOG.md`, `Cargo.toml`, `Cargo.lock`) для `check-version`;
  - `rust` — `src-tauri/`, `tools/`, toolchain, а также `contract.fixture.json` и `styles.css`, которые Rust-тесты включают через `include_str!`;
  - `release` — релизные скрипты, `verify-update`, код updater, `tauri.conf.json`, lockfile npm (CLI подписи), `ci.yml`/`release.yml`.
- Push в `main`, ручной запуск и любая ошибка определения (API, лимит 3000 файлов) — запускаются все jobs. Пропуск проверки никогда не следствие сбоя.
- Документация (`*.md` кроме `CHANGELOG.md`, `.claude/`) workflow не запускает.
- Кеш Rust (Linux): восстанавливается везде, сохраняется только с `main`, только зависимости.

## Windows Check
- Причина промаха кеша в прогоне 49798807177: кеш, сохранённый из PR, виден только этому PR, а `windows-build.yml` на `main` никогда не запускался; предыдущий прогон PR был отменён до сохранения. К тому же кеш весил 1,58 ГБ (debug + test + release + сборка v0.2.0) и сохранялся ~3 мин.
- Теперь кеш зависимостей сохраняет только Windows Check на `main` (после merge с изменениями Rust). Его восстанавливают все PR и Full Windows Build. Перед сохранением `cargo clean -p local-ai` удаляет артефакты самого приложения: они меняются в каждом коммите и пересобираются всё равно.
- Точный ключ `cargo-windows-nodebug-<hash(rust-toolchain.toml, Cargo.lock)>` без `restore-keys`: старый target с другими версиями зависимостей только раздувает кеш.
- Отклонено:
  - **incremental compilation** — в CI каждая сборка на новом runner, incremental-данные велики, плохо переносятся через кеш и не дают выигрыша для зависимостей; оставлено `CARGO_INCREMENTAL=0`;
  - **sccache** — потребовал бы стороннее action и GHA-кеш как бэкенд (лимит 10 ГБ на репозиторий, тот же канал), при уже закешированных зависимостях выигрыш — только на крейте приложения, который sccache почти не ускоряет (линковка, тесты). Дополнительный сервис без заметной пользы.

## Full Windows Build
- Шаги build-job `release.yml` с теми же скриптами (`version.sh`, `quality-gates.sh`, `tauri build`, `package.sh`) — релиз не может упасть на том, что здесь не выполнялось.
- Кеш зависимостей Windows Check только читается (не сохраняется). Release-профиль (LTO, `codegen-units=1`) собирается без кеша, как в `release.yml`.
- Сценарии установщика: установка в путь с пробелами и кириллицей, первый запуск создаёт `data\`, WebView2 не в `%LOCALAPPDATA%`, `/P /UPDATE` сохраняет данные, удаление сохраняет данные, `/DELETEAPPDATA` удаляет.
- Обновление (`scripts/ci/windows-upgrade.ps1`), два прогона:
  1. данные v0.2.0 в `%APPDATA%` → опубликованная **v0.2.1** на Z: (реальный путь владельца) → `/P /UPDATE` текущей сборкой;
  2. данные v0.2.0 → текущая сборка на Z: → `/P /UPDATE` текущей сборкой (перенос кодом текущей версии).
  Проверяются настройки и выбранные папки, копия журналов, неизменность AppData, метка переноса, отсутствие записей вне папки установки (исключения ADR 0002, раздел 6), отсутствие повторного переноса, невосстановление устаревшей копии.
- **v0.2.0 больше не собирается.** Её БД создаёт `scripts/ci/v020-appdata.py` из файлов миграций v0.2.0 (git blob id сверяются с `ccd8bc1`, изменённый файл — ошибка), так же как её runner миграций: WAL, по транзакции на файл, `user_version`. Процесс завершается без закрытия БД — настройки остаются в `-wal`, как у остановленного приложения.
- **v0.2.1** скачивается из опубликованного релиза (`gh release download`, `GITHUB_TOKEN` `contents: read`) и проверяется по SHA-256 из workflow (`37e86eea…677b`, совпадает с телом релиза и с файлом, скачанным 2026-12-16). Не совпало — job падает.
- Удалён PowerShell-шаг подписи одноразовым ключом: то же (и больше) делает job `release-rehearsal`, а подпись в `release.yml` выполняется на Linux.
- `release-rehearsal` без изменений.

## Release
`release.yml` не изменён. Нет кешей, нет артефактов PR, секреты только в шаге Sign, проверка provenance CLI, SHA-256, проверка draft. `scripts/release/workflow.test.mjs` проверяет: релиз без кешей; кеши сохраняются только с push в `main`; Full Windows Build не сохраняет кеш и использует ключ Windows Check; v0.2.1 с зафиксированным SHA-256 и одна сборка `tauri build`.

## Когда запускать Full Windows Build
- перед приёмкой этапа и перед релизом;
- после изменений установщика (`src-tauri/windows/`, `tauri.conf.json` bundle), хранения данных и миграций, updater — перед merge;
- по просьбе владельца.
Не запускать повторно без изменений, которые он проверяет.

## Замеры
См. раздел «До / после» в описании PR оптимизации; итоговые цифры — ниже после первых прогонов.
