# Отчёт по этапу 1 — Desktop foundation

Дата: 2026-12-15. PR: [#1](https://github.com/JmeTruffle/local-ai/pull/1) (ветка `claude/project-thread-ktoc3g` → `main`, не смержен).

## Сделано
- Tauri 2.13.1 + React 19.3 + TypeScript 6.0 + Vite 8.4 + Tailwind 4.3 + shadcn/ui; нативное окно «Local AI».
- Rust: SQLite (`rusqlite` 0.44, bundled SQLite 3.55.0) в `app_data_dir()`, миграции через `PRAGMA user_version` в транзакциях, сервис настроек с валидацией, команда сведений о приложении, ошибки `{ code, message }`.
- Безопасность: CSP, `freezePrototype`, capability даёт WebView только `get_app_info`, `get_settings`, `set_theme`; нет плагинов shell/fs/http/sql; `unsafe` и `unwrap` запрещены линтами.
- UI: экран «Настройки» — тема system/light/dark (SQLite + заголовок окна), «О приложении» с реальными данными, понятные ошибки хранилища без бесполезной кнопки повтора.
- CI: Linux-проверки на PR; Windows clippy/test/NSIS по метке `windows-build`; минимальные права токена, actions по SHA, артефакт 7 дней.
- Скрипты (только чтение): `scripts/windows-preflight.ps1`, `scripts/measure-app-memory.ps1`.

## Проверки
| Окружение | Команда | Результат |
|---|---|---|
| Облачный Linux-контейнер | `npm run check` | exit 0; 26 тестов |
| Облачный Linux-контейнер | `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo test --locked` | exit 0; 15 тестов |
| Облачный Linux-контейнер, Xvfb | release build, запуск | окно, IPC, сохранение темы после перезапуска, повреждённая БД не изменена (sha256 до/после совпадает) |
| CI `ubuntu-latest` | Frontend, Rust | success |
| CI `windows-latest` | `npm test`, `npm run build`, `cargo clippy -D warnings`, `cargo test`, `tauri build --bundles nsis` | success, run 49597483755 |
| ПК владельца, Windows 11 x64 | ручная установка и запуск v0.1.0 | установка и запуск успешны, интерфейс и настройки работают, SQLite 3.55.0, схема 1 (отчёт владельца) |

## Измерения
- Диспетчер задач, группа Local AI (владелец): RAM 3,9 МБ, CPU 0%, Disk 0 МБ/с, Network 0 Мбит/с. Это предварительное значение: оно не включает дочерние процессы WebView2 и не является суммарным потреблением.
- Суммарный private working set и CPU дерева процессов за 60 с не измерены. Метод: `scripts/measure-app-memory.ps1` (на Windows не запускался). Ориентир бюджета — ≤200 MiB private working set и <1% CPU.

## Критерии приёмки
| # | Критерий | Статус |
|---|---|---|
| 1 | Gates в контейнере и Windows CI | выполнен (format и lint только на Linux, от ОС не зависят) |
| 2 | Окно на ПК, DPI 100/125/150% | окно подтверждено владельцем; DPI не подтверждён |
| 3 | Тема сохраняется после перезапуска | подтверждено на Linux; на Windows не подтверждено |
| 4 | «О приложении» с реальными данными | выполнен (Windows: SQLite 3.55.0, схема 1) |
| 5 | Rust-тесты миграций, повреждения, валидации | выполнен |
| 6 | Frontend-тесты валидаторов, хуков (StrictMode), ошибок | выполнен |
| 7 | CSP, минимальные capabilities, без `any`/`unwrap` | выполнен |
| 8 | Idle RAM/CPU release-сборки с WebView2 | не выполнен (есть только предварительный замер без WebView2) |
| 9 | README и ROADMAP | выполнен |

## Ограничения
- Гарантия сохранности БД распространяется только на действия приложения; пределы — ADR 0001, п. 8.
- Установщик не подписан. WebView2 bootstrapper скачивается установщиком только при отсутствии runtime.

## Что осталось проверить владельцу
1. Тема «Тёмная» сохраняется после закрытия и открытия.
2. Вид при масштабе 125% и 150%.
3. Запустить `scripts/measure-app-memory.ps1` в простое и прислать итоговые строки.

## Следующий этап
Этап 2 — Runtime Manager + Bonsai, план: `docs/STAGE2_PLAN.md`. Начинается только после утверждения плана и решения о merge PR #1.
