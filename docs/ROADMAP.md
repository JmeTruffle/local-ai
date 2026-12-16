# Roadmap / gates

Все этапы изначально не начаты. Обновляй только по результатам реальной реализации и проверок. Каждый этап заканчивается отчётом и согласием владельца на следующий.

## 0. Preflight и архитектурное решение — done (2026-12-15, план утверждён владельцем)
Проверить git status, структуру проекта, Rust/Cargo/MSVC, Node/package manager, WebView2, свободное место Z:, установленный runtime и API без его изменения. Проверить официальные контракты Tauri, PrismML, OpenCode (только проектирование). Определить пути app data отдельно от runtime, package manager, реалистичный бюджет, риски Windows и безопасность. Зафиксировать короткий план. Не запускать вторую модель и не устанавливать глобальные зависимости без согласия.
Gate: фактический отчёт, список prerequisites и безопасный план этапа 1.

**Факт на 2026-12-15.** Владелец утвердил стек, структуру, ADR 0001 и план этапа 1; разрешил GitHub Actions для Windows-сборки. Отсутствие Remote Control не блокирует этап 1.
- Выполнено: репозиторий проверен (пустой, private); файлы требований добавлены; версии зависимостей сверены с npm/crates.io/nodejs/Tauri docs; установка Bonsai прочитана только на чтение (сборка `prism-b12368-cefef7c cuda-13.3`, порт 8080 и MTP on/16K в штатном скрипте). Подробно: `docs/PREFLIGHT.md`.
- Сведения о ПК — из диагностики владельца (см. `docs/PREFLIGHT.md`, раздел «Подтверждено владельцем»), а не из проверок Claude.
- Отложено до соответствующих этапов (ручная проверка владельцем): WebView2 Runtime (этап 1, при первом запуске сборки), NVML (этап 4), CLI-флаги `llama-server --help` (этап 2). Read-only `scripts/windows-preflight.ps1` на Windows ещё не запускался.
- Предложения: окружения и хранение — `docs/decisions/0001-foundation.md`; план и критерии этапа 1 — `docs/STAGE1_PLAN.md`.

## 1. Desktop foundation — done с оговорками (PR #1 merged 2026-12-15 с согласия владельца; часть ручных проверок перенесена в приёмку v0.2.0)
Tauri 2, Rust, React/TS/Vite, выбранный UI stack, минимальная оболочка, theme, typed IPC с одним реальным системным запросом, SQLite migrations, error handling, документация и quality scripts. Без моковых чатов/метрик в production, без agent/network реализации.
Gate: typecheck/lint/tests/build, Rust fmt/clippy/tests; запуск окна Windows и проверка persistence. Если toolchain не установлен — честно отметить blocker.

**Факт на 2026-12-15.** Автоматические проверки пройдены на Linux и Windows CI; ручная проверка владельцем на ПК выполнена частично (см. ниже).
- Облачный Linux-контейнер: `npm run check` (typecheck, lint, format, 26 Vitest-тестов, build) — exit 0; `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo test --locked` (15 тестов) — exit 0.
- Linux smoke (Xvfb, release build без bundle): окно открывается, IPC и capabilities работают, тема сохраняется после перезапуска, повреждённый файл БД остаётся побайтно неизменным и показывается как ошибка. Это не Windows acceptance.
- CI `ubuntu-latest` (PR #1, commit 6e974cc): Frontend и Rust (fmt/clippy/test) — success.
- CI `windows-latest` (PR #1, commit 6e974cc, запуск по метке после подтверждения нулевого бюджета): `npm test`, `npm run build`, `cargo clippy -D warnings`, `cargo test`, `tauri build --bundles nsis` — success; NSIS-установщик сохранён как артефакт run 49597483755 (7 дней).
- Ручная проверка владельцем на ПК (Windows 11 x64, 2026-12-15, источник — отчёт владельца): установщик v0.1.0 устанавливается, приложение запускается, интерфейс работает, настройки доступны; «О приложении»: SQLite 3.55.0, версия схемы 1.
- Предварительный замер владельца в Диспетчере задач (группа Local AI): RAM 3,9 МБ, CPU 0%, Disk 0 МБ/с, Network 0 Мбит/с. 3,9 МБ — **не** суммарное потребление: не включает дочерние процессы WebView2. Полный замер дерева процессов — `scripts/measure-app-memory.ps1` (на Windows ещё не запускался).
- **Не выполнено (перенесено решением владельца в приёмку v0.2.0, не отмечать заранее):** сохранение темы после перезапуска на Windows, вид при DPI 100/125/150%, private working set и CPU приложения вместе с WebView2 за 60 с.
- Итоговый отчёт: `docs/STAGE1_REPORT.md`.

## 2. Runtime lifecycle + Bonsai — done с оговорками (основная ручная приёмка v0.2.0 пройдена владельцем 2026-12-15, merge PR #2 разрешён; часть ручных проверок перенесена в приёмку этапа 2.1) (план: `docs/STAGE2_PLAN.md`)
Импорт существующей установки и профиля; validation; managed/external modes; supervisor, logs, health, cancel startup, shutdown, port conflict, resource preflight. Проверить реальные флаги, не менять Bonsai. Auto-start только по сохранённой настройке.
Защита от дублей (требование владельца, 2026-12-15): только один экземпляр приложения (второй запуск активирует первое окно и завершается); не более одного LLM-процесса, запущенного приложением; не запускать managed-сервер, если порт занят или уже работает llama-server, не принадлежащий приложению; повторные/параллельные команды start/stop не создают второй процесс.
Gate: ручной start/stop/restart, external server untouched, error handling, отсутствие owned orphan processes, второй экземпляр приложения не запускает второй сервер.


**Факт на 2026-12-15.** Автоматические проверки пройдены на Linux и Windows CI; основная ручная приёмка на ПК владельца пройдена. Подробно: `docs/STAGE2_REPORT.md`.
- Облачный Linux-контейнер: `npm run check` (49 тестов), Rust fmt/clippy/test (77 unit + 15 integration с fake-сервером) — exit 0; Xvfb smoke release-сборки.
- CI `windows-latest` (3e1a4b0, run 49654715666): 75 unit + 16 integration, NSIS `Local AI_0.2.0_x64-setup.exe` — success.
- Первая попытка приёмки остановлена ошибкой: не находился проектор `Ternary-Bonsai-2.5-27B-mmproj-Q8_0.gguf`. Исправлено в 3e1a4b0 (поиск по `start_llama_server.ps1`, проверка GGUF `clip`, русские сообщения об ошибках).
- Ручная приёмка владельцем (Windows 11 x64, исправленная v0.2.0): обнаружение Bonsai и vision-проектора; запуск профилей 8K и 16K; штатная остановка; освобождение порта 8080 и VRAM; отмена запуска на предупреждении preflight; автозапуск модели; проверки авторизации API и CORS для профиля 8K; single instance (одно окно при повторном запуске).
- **Не подтверждено вручную (перенесено в приёмку v0.2.1/v0.2.2, не отмечать выполненным):** установка поверх v0.1.0 с копией `.v1.bak`; авторизация/CORS для профиля 16K; остановка во время загрузки модели; подключение к серверу штатного скрипта и отключение без его остановки; завершение `llama-server` через Job Object при убийстве Local AI; отсутствие содержимого промптов в журнале сервера; неизменность файлов `Z:\LocalAI\Bonsai-demo`; shared GPU memory; из этапа 1 — тема после перезапуска, DPI 100/125/150 %, `scripts/measure-app-memory.ps1`.

## 2.1. UI/UX Foundation + Auto Updater — in progress (реализация начата 2026-12-15; план: `docs/STAGE2_1_PLAN.md`)
Добавлен по запросу владельца 2026-12-15. План, ADR 0002, `docs/RELEASES.md`, макеты и разделение на две версии утверждены владельцем 2026-12-15 (редакция 3 документов). Реализация начинается после приёмки v0.2.0 и отдельного разрешения на merge PR #2.
- **Автообновление:** официальный `tauri-plugin-updater` (проверка подписи и установка) плюс собственный строгий HTTP-обмен с приватными GitHub Releases этого репозитория. Fine-grained token хранится в Windows Credential Manager. Подпись minisign привязана к версии, downgrade запрещён. Безопасная установка через `MaintenanceGate` и Supervisor.
- **Подпись:** автоматически в GitHub Actions этого репозитория, отдельные jobs `build` → `sign` → `verify` → `draft` с минимальными правами; публикация draft — только владелец. Ограничение изоляции repository secrets на текущем тарифе принято владельцем; полной изоляции ключа нет (ADR 0002, раздел 2).
- **Интерфейс:** единая визуальная система (`.claude/rules/design.md`), страницы «Модели» и «Настройки» без изменения логики Rust/IPC/SQLite/Runtime Manager.
- **Хранение данных** (требование владельца 2026-12-15, первым в v0.2.1): все данные приложения — в `data\` рядом с exe в выбранной при установке папке (`StoragePaths`), профиль WebView2 там же, однократная проверяемая миграция из AppData без удаления источника, без возврата в AppData при ошибке; обновления и удаление по умолчанию данные сохраняют.
- **Два PR:** A — хранение данных, updater и release pipeline (v0.2.1, последняя ручная установка); B — редизайн (v0.2.2, доставляется автообновлением).

**Факт на 2026-12-16.** PR A слит (`#3`, hotfix `#4`, `#5`), v0.2.1 выпущена через `release.yml` (все пять jobs) и опубликована владельцем. Основная ручная приёмка v0.2.1 на ПК владельца пройдена: установка на Z:, данные и профиль WebView2 в `Z:\LocalAI\App\Local AI\data`, Bonsai запускается и останавливается, токен и проверка обновлений работают. Не подтверждены вручную: полная миграция БД v0.2.0 из AppData и остальные пункты gate ниже. Отчёт: `docs/STAGE2_1_REPORT.md`. PR B (v0.2.2) начат 2026-12-16 с разрешения владельца; реализация — в `docs/STAGE2_1_PLAN.md` («Факт реализации»), ожидает CI, ревью и решения владельца.

Gate:
- автоматические проверки в контейнере и Windows CI;
- ручная проверка владельцем на ПК: обновление v0.2.1 → v0.2.2 без ручного скачивания, отказ при отозванном токене, офлайн-запуск, сохранность БД, настроек и Bonsai, вид в обеих темах при DPI 100/125/150 %, хранение данных рядом с приложением и миграция из AppData;
- пункты, перенесённые из приёмки v0.2.0 (список в `docs/STAGE2_1_PLAN.md`, «Gate»).

## 2.2. Qwen4-35B-A3B + DFlash2: исследование совместимости и интеграция — pending (добавлен по запросу владельца 2026-12-15)
Начинается только после завершения этапа 2.1 и согласия владельца. До согласования ничего не скачивается и не реализуется.
- **Исследование:**
  - проверить по официальным источникам существование, лицензию и формат весов Qwen4-35B-A3B;
  - выяснить, что такое DFlash2 и как он запускается (runtime, флаги, требования к версии);
  - оценить совместимость с целевым ПК: RTX 5060 8 ГБ, RAM 16 ГБ, SATA SSD — квантизации, MoE-offload, контекст, VRAM и RAM без обещаний заранее.
- **Предложение владельцу:** источник, версия, размер, место на диске (не на C:), профиль запуска, отдельный adapter или профиль в существующем `RuntimeAdapter`.
- **Интеграция** — только после согласия:
  - один активный runtime;
  - без изменения Bonsai;
  - реальные измерения: время до готовности, TTFT, tokens/s, RAM/VRAM.

Gate: отчёт о совместимости с фактами и источниками; после согласования — запуск и остановка через Runtime Manager, сравнение с Bonsai на одинаковых задачах.

## 3. Chat vertical slice — pending
Streaming API, cancellation, request IDs, сохранение истории, безопасный Markdown/code, reasoning при поддержке, context usage, settings. Простейшая полезная версия чата без интернета.
Gate: реальный запрос к Bonsai, остановка, retry, восстановление истории, failure/cancel states. Проверки из testing.md.

## 4. Monitoring + MVP release — pending
Реальные system/process RAM, VRAM, GPU/CPU, pagefile, диск, tokens/s/TTFT, context при доступности. Sampling и bounded logs. Измерить накладные расходы release build. Проверить 8K baseline, постепенно тестировать больше контекста отдельно от MTP/KV изменений. Сборка Windows installer локально; подпись не заявлять без сертификата.
Gate: полный MVP acceptance из PRODUCT_SPEC, documented measurements, release smoke test.

## 5. Coding agent — pending
Проверить установленную версию OpenCode и её API/permission capabilities; integration via adapter, local provider only, explicit workspace; read-only first, затем edit/execute с approvals, реальные diff и команды, iterations/time budgets, cancel, resume при безопасной возможности. Не строить собственный универсальный agent framework. Не имитировать sandbox. При невозможности реализовать права оставить режим read-only и сообщить.
Gate: отдельный тестовый repo, tsc/lint/test, ошибка → исправление → повторный запуск; запрет вне scope и повторного approval; остановка и Git preservation.

## 6. Other runtimes + model benchmarking — pending
Добавлять модели/адаптеры по одному после верификации совместимости; не скачивать всё автоматически. Qwen/LookAtMyQuant, MiniCPM — кандидаты. Сравнить реальные задачи React/TypeScript/Next.js/Python с тестами; качество важнее t/s.
Gate: переключение без двойной загрузки, reproducible benchmark, выбор профиля владельцем.

## 7. Optional tools / internet — pending
Context7/MCP, remote search/reader через отдельный VPS только после настройки владельцем; явные permissions, HTTPS/private link, SSRF защиты на reader, no secrets/source upload by default. Offline regression. Не вводить обязательные платные API.
Gate: реальный поиск, ссылки, контроль исходящих данных, offline mode, безопасная отмена.
