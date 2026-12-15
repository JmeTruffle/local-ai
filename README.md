# Local AI

Персональное desktop-приложение для Windows 11 x64 для работы с локальными LLM. Стек: Tauri 2, Rust, React, TypeScript, Vite, Tailwind CSS, shadcn/ui, SQLite. Требования проекта: `CLAUDE.md`, `.claude/rules/`, `docs/PRODUCT_SPEC.md`, `docs/ROADMAP.md`.

Текущее состояние — этап 1 (Desktop foundation): окно, тема system/light/dark с сохранением в SQLite, сведения о приложении. Чата, управления моделями и мониторинга пока нет.

## Где что выполняется
- Разработка и проверки — в репозитории и облачном Linux-окружении.
- Windows-проверки и установщик — GitHub Actions (`.github/workflows/windows-build.yml`), запуск вручную или меткой `windows-build` на PR.
- ПК владельца — только запуск собранного установщика и диагностика. Устанавливать Rust, MSVC или Node.js на ПК не нужно.

## Требования для разработки
- Node.js `^22.22.2 || ^24.15.0 || >=26` (требование Vitest 5 и jsdom 31), npm.
- Rust 1.100.1 из `rust-toolchain.toml` (`rustup toolchain install`).
- Linux: `libwebkit2gtk-4.1-dev libxdo-dev libssl-dev librsvg2-dev`.
- Windows (только если собирать локально): MSVC Build Tools с «Desktop development with C++», WebView2 Runtime.

## Команды
```bash
npm ci
npm run typecheck      # tsc --noEmit
npm run lint           # eslint, 0 warnings
npm run format:check   # prettier
npm run test           # vitest run
npm run build          # production frontend → dist/
npm run check          # всё вышеперечисленное

cd src-tauri           # требует собранный dist/
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked

npx tauri build --bundles nsis   # Windows-установщик (на Windows)
```

Замер потребления на Windows (только чтение, приложение вместе с дочерними WebView2):
```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\measure-app-memory.ps1
```

## Данные
- Настройки и БД: стандартная папка данных приложения Tauri `app_data_dir()`; на Windows `%APPDATA%\com.jmetruffle.localai\local-ai.sqlite3`. Фактический путь виден в разделе «О приложении».
- WebView2 хранит свой профиль в `%LOCALAPPDATA%\com.jmetruffle.localai\`.
- Модели и runtime внешние и не копируются (Bonsai остаётся в `Z:\LocalAI\Bonsai-demo`). Выбор отдельной папки для больших данных — в последующих этапах (ADR 0001, п. 7).
- Приложение ничего не отправляет в сеть; телеметрии нет.

## Troubleshooting
- **«Настройки недоступны» / «База данных недоступна»**: приложение не смогло открыть или мигрировать БД. Файл не удаляется и не перезаписывается. Путь и причина — в «О приложении». Можно переименовать файл (приложение создаст новую БД при следующем запуске) или восстановить его из копии. Не удаляйте рядом лежащие `local-ai.sqlite3-wal` и `-shm`: в них могут быть последние изменения. Пределы этой гарантии — ADR 0001, п. 8.
- **SmartScreen при установке**: установщик не подписан. Подпись не заявляется.
- **Нет WebView2**: установщик NSIS скачивает WebView2 bootstrapper только если runtime отсутствует (в Windows 11 он предустановлен).
