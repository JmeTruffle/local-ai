---
paths:
  - "src/**"
  - "**/*.tsx"
  - "**/*.ts"
  - "**/*.css"
---
# React / TypeScript

- React + Vite, strict TypeScript. `any`, необоснованные assertions, `@ts-ignore`, отключение strict/lint запрещены. `unknown` для внешних payload с runtime validation, discriminated unions для состояний и событий.
- Feature-first; маленькие компоненты, именованные экспорты, hooks для поведения, чистые функции для вычислений. Не создавать общий компонент для одного использования без пользы. Не копировать код, но не абстрагировать преждевременно.
- Один источник состояния. Локальный state по умолчанию, shared store только при необходимости; не дублировать состояние backend. Не хранить токены, пароли и весь лог в localStorage.
- Эффекты только для внешней синхронизации, корректная отмена/cleanup, Strict Mode. Не мутировать refs во время render (кроме допустимой инициализации). Не подавлять deps warnings. Для функционального generic state использовать lazy initializer/updater с обёрткой.
- Typed IPC facade, UI не вызывает произвольные Rust commands из JSX; ошибки и progress имеют понятные состояния. Обработка stale events по request ID. Отписка listeners на unmount. Streaming с batch updates, не перерисовывать весь чат на каждый токен.
- Markdown/code: безопасный renderer, raw HTML выключен, ссылки проверяются; не исполнять содержимое ответов. Code copy, keyboard focus, scroll anchoring; длинные чаты пагинировать/виртуализировать по измерениям.
- Состояния idle/loading/empty/error/disabled/cancelled/ready явно; кнопки действительно работают. Не показывать fake progress. Системные метрики не измерять в WebView.
- Один выбранный package manager и lockfile. Минимум runtime dependencies; не использовать Next.js, Electron, тяжёлые chart packages или глобальные state frameworks без причины.
- ESLint, TypeScript, Vitest/RTL: реальные rerender, renderHook, StrictMode, cleanup и fake timers; никаких placeholder asserts. Сначала проверять публичные API библиотек по установленной версии.
