# План этапа 1 — Desktop foundation

Статус: **утверждён владельцем 2026-12-15**, реализуется в отдельной ветке с PR. Уточнения владельца зафиксированы в `.claude/rules/` (Git/CI, хранение, Runtime Manager, безопасность).

## Цель
Минимальная, но настоящая оболочка Tauri 2: окно Windows, тема system/dark/light, typed IPC с одним реальным системным запросом, SQLite с миграциями и сохранением настройки между перезапусками, обработка ошибок, quality scripts и Windows CI. Без чата, runtime, метрик и агентов (этапы 2–5).

## Вертикальный срез
1. Rust при старте открывает SQLite в каталоге данных приложения (`app_data_dir()` Tauri → `%APPDATA%\<identifier>\local-ai.sqlite3`), включает `foreign_keys`, `journal_mode=WAL`, применяет миграции в транзакции.
2. IPC-команды (бизнес-логика вне handler'ов):
   - `get_app_info` → `{ appVersion, dataDir, schemaVersion, sqliteVersion, os }` — реальный системный запрос, без заглушек;
   - `get_settings` / `set_theme(theme: "system" | "dark" | "light")` — валидация на Rust, запись в таблицу `settings`.
3. UI: одно окно с нативной рамкой; заголовок «Local AI», экран «Настройки» с переключателем темы и блоком «О приложении» (данные `get_app_info`). Пустых разделов чата/моделей/мониторинга не добавляем.
4. Ошибки: Rust `AppError` (`thiserror`) → сериализуемый `{ code, message }` без stack trace; на фронте discriminated union `Result`, React error boundary.
5. Повреждённая БД или ошибка миграции: файл не удаляется и не перезаписывается; приложение показывает ошибку с путём к файлу, настройки недоступны до решения владельца.
6. Ручная проверка: запустить Windows-сборку, сменить тему, закрыть, открыть — тема сохранилась; переименовать БД — приложение создаёт новую пустую БД.

## Структура проекта (только то, что появится на этапе 1)
```
.github/workflows/ci.yml          # Linux: frontend + Rust checks; Windows: clippy/test + tauri build (артефакт)
package.json, package-lock.json   # npm
index.html, vite.config.ts, tsconfig.json, tsconfig.node.json
eslint.config.js, .prettierrc.json, components.json (shadcn)
rust-toolchain.toml               # фиксированный stable + rustfmt, clippy
src/
  main.tsx
  styles.css                      # Tailwind 4 + semantic tokens
  app/App.tsx, app/ErrorBoundary.tsx
  features/settings/              # SettingsScreen, ThemeSelect, useTheme (+ тесты)
  shared/ipc/                     # commands.ts (typed facade), dto.ts, validate.ts (+ тесты)
  shared/ui/                      # только используемые shadcn-компоненты
  shared/lib/cn.ts
src-tauri/
  Cargo.toml, Cargo.lock, build.rs, tauri.conf.json
  capabilities/default.json       # минимум: core:default, без shell/fs/http
  migrations/0001_init.sql        # settings(key TEXT PK, value TEXT NOT NULL, updated_at)
  src/main.rs, lib.rs, error.rs
  src/commands/mod.rs             # тонкие handlers
  src/storage/{mod.rs,migrations.rs,settings.rs}
  src/app_info.rs
README.md                          # реальные команды, пути данных, troubleshooting
docs/decisions/0001-foundation.md
```
`runtime/`, `chat/`, `telemetry/`, `agents/`, `security/` не создаются до своих этапов.

## Зависимости (версии проверены 2026-12-15; фиксируются lockfile)
Frontend runtime:
| Пакет | Версия | Зачем |
|---|---|---|
| react, react-dom | 19.3.1 | UI |
| @tauri-apps/api | 2.13.0 | `invoke` |
| tailwindcss, @tailwindcss/vite | 4.3.5 | стили |
| shadcn-компоненты | генерируются CLI `shadcn` 4.24.1 в `src/shared/ui`; их runtime-зависимости (Radix, `class-variance-authority`, `clsx`, `tailwind-merge`) — только для реально добавленных компонентов | UI-кит |
| lucide-react | 1.92.0 | иконки (стандарт shadcn) |

Frontend dev:
| Пакет | Версия | Примечание |
|---|---|---|
| vite | 8.4.4 | Node `^20.19 \|\| >=22.12` |
| @vitejs/plugin-react | 6.3.1 | peer `vite ^8` |
| typescript | 6.0.3 | 7.x не поддерживается typescript-eslint |
| @tauri-apps/cli | 2.13.1 | |
| eslint 10.17.0, @eslint/js 10.0.1, typescript-eslint 8.76.0, eslint-plugin-react-hooks 7.1.1, eslint-plugin-react-refresh 0.5.8 | | peers совместимы |
| prettier | 3.10.3 | format check |
| vitest | 5.1.2 | Node `^22.12 \|\| ^24 \|\| >=26` |
| @testing-library/react 16.3.3, @testing-library/dom 10.4.2 | | |
| jsdom | 31.3.0 | Node `^22.22.2 \|\| ^24.15 \|\| >=26` |
| @types/react, @types/react-dom | 19.x | |

Rust:
| Crate | Версия | MSRV | Зачем |
|---|---|---|---|
| tauri | 2.13.1 | 1.95 | ядро (3.0 только alpha — не используем) |
| tauri-build | 2.8.1 | 1.95 | build script |
| rusqlite (`bundled`) | 0.44.0 | 1.89 | SQLite в процессе Rust, без системной библиотеки |
| serde, serde_json | 1.0.230 / 1.0.157 | | DTO |
| thiserror | 2.0.21 | 1.77 | ошибки |
| tracing, tracing-subscriber | 0.1.45 / 0.3.24 | | диагностика (без содержимого пользователя) |

Сознательно **не** берём: `tauri-plugin-sql` (даёт WebView прямой SQL — нарушает границу доверия), `tauri-plugin-shell`/`fs`/`http`/`opener` (не нужны), ORM, state-менеджеры, `rusqlite_migration` (миграции через `PRAGMA user_version` ~50 строк с тестами), `zod` (несколько DTO — ручные валидаторы с тестами), `tokio` напрямую (используем async runtime Tauri, пока нет своих задач).

## Инструменты
- Облако: Node 22.23.5 (удовлетворяет всем engines), Rust 1.97.0 → проект фиксирует `rust-toolchain.toml` на 1.100.1 (rustup установит в контейнере и CI); WebKitGTK dev-пакеты ставятся только в контейнер для `cargo clippy/test`.
- CI: GitHub Actions, `ubuntu-latest` (frontend + Rust) и `windows-latest` (clippy/test + `tauri build` без подписи, артефакт NSIS). Бесплатная квота GitHub Free — $12/мес вычислений, Windows $0.010/мин (≈1200 мин), при исчерпании без способа оплаты запуски блокируются, а не оплачиваются. Источник: https://docs.github.com/en/billing/concepts/product-billing/github-actions
- ПК владельца: ничего не устанавливается. Для ручной проверки скачивается артефакт CI; установщик не подписан — SmartScreen покажет предупреждение.

## Quality gates (npm scripts будут созданы на этапе 1)
`npm run typecheck` (`tsc --noEmit`), `npm run lint`, `npm run format:check`, `npm run test` (`vitest run`), `npm run build`; в `src-tauri`: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`; Windows: `npm run tauri build` в CI.

## Критерии приёмки этапа 1
1. Все gates выше проходят в контейнере (Linux) и в Windows CI; в отчёте — команды, exit codes, ссылки на прогоны.
2. Windows-артефакт собирается в CI; владелец запускает его на ПК, окно открывается с нативной рамкой, корректно при 100/125/150% DPI.
3. Тема system/dark/light переключается и сохраняется после перезапуска (данные в SQLite, не в localStorage).
4. «О приложении» показывает реальные версию, путь данных, версию схемы и SQLite.
5. Rust-тесты: миграции на пустой и уже мигрированной БД, отказ при неизвестной/повреждённой версии схемы, валидация `set_theme` (невалидное значение → код ошибки), round-trip настроек во временной БД.
6. Frontend-тесты: валидаторы DTO (валидный/невалидный payload), `useTheme` с `renderHook` в StrictMode, ошибка IPC отображается состоянием error.
7. Безопасность: CSP задан, capabilities только `core:default`, нет remote URL, нет `any`/`@ts-ignore`/`unwrap` на путях IO.
8. Idle-ресурсы release-сборки замеряются вручную на ПК (ориентир ≤200 MiB private working set с WebView2, CPU <1%) — фиксируется как измерение, не как gate этапа 1.
9. README с реальными командами; ROADMAP обновлён фактическим статусом.
