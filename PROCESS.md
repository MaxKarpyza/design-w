# PROCESS.md — журнал выполнения ТЗ

Рабочий отчёт по [`LLM_IN_APP.md`](LLM_IN_APP.md). Здесь ведётся лог того, что сделано по
решениям R1–R33, что проверено и что осталось. Записи идут от старых к новым: новый шаг
дописывается в конец раздела «Журнал».

Формат записи: дата, коммит, что сделано, по каким решениям ТЗ, чем проверено. Не выдаём
частичное за сделанное: если проверка не запускалась, это написано прямо.

---

## Состояние

- Ветка: `main`, запушено в `origin` (`https://github.com/mibazarow/design-s.git`).
- История шагов — в разделе «Журнал» ниже; источник истины — `git log`.
- Готовы этапы R24: **этап 1** (агентский крейт, вырезание R18, идентичность R30, отказ от
  AppImage R26) и часть этапа 2 (скиллы R29, файлы R27, настройки/профили R13).
- Не готово: панель агента в UI (R22, R33), история прогонов (R11, R12), вложения в композер
  (R27.1–R27.2), инструменты буфера/сети/браузера (R5, R7).

---

## Что сделано

### 1. Агентский крейт `crates/agent` (R19, R4, R8, R2, R32)

Новый крейт L6 `figcraft-agent`, 18 файлов Rust, ~5000 строк вместе с `Cargo.toml` и
`build.rs`. Разложен по швам из спецификации (§4.1):

| Модуль | Что внутри | Решения |
|---|---|---|
| `provider/` | OpenAI-совместимый стриминг через `ureq`: инкрементальный SSE-парсер, сборка фрагментов tool-call (полу-вызов отбрасывается), ретраи только до первого байта, `Retry-After`, тип `Secret` с маскировкой в `Debug`/`Display` | R13, R19, R32 |
| `context/` | Оценка токенов по классам символов с коридором калибровки, бюджеты §4.2, честный хвост усечения, append-only транскрипт, трёхслойная защита пар tool-call/result, инкрементальная компакция с выравниванием границы | R4.1, R4.3, R4.5 |
| `tools/` | 16 основных инструментов, 22 групповых за `enable_tools`, конверт `{ok, data, error}` + строка `Hint:`; `SessionHost` гоняет всё через `Session::execute_as` | R8, R19, R4.4 |
| `run/` | Мягкий стоп на границе команды, интервенции на следующем шаге, детект зацикливания с одной подсказкой, предохранители по шагам/времени/тишине, порог стоимости, английский системный промпт | R2, R4.4, R32 |
| `skills/` | 86 скиллов и `index.toml` вкомпилированы через `build.rs`; ядро 24 строки со `★`-триггерами, лексический `skill_search`, отказ на `manual_only` без явной просьбы, лимит 2 тела / 12000 символов | R29 |
| `files/` | Три инструмента R27 в пределах корней, обязательное чтение перед записью, отказ при изменении файла на диске, подтверждение перезаписи вне папки документа | R27.3 |
| `settings.rs` | Профили в `agent.json`, экспорт с замаскированными ключами, отказ сохранять модель без tool-call | R13 |
| `journal.rs` | Строка на запрос: оценка против факта, отпечаток префикса, размеры блоков, стоимость | R4.4, R32 |

Все действия агента идут через реестр команд движка (`node.create`, `node.set`,
`command.batch`, `edit.undo`…): прямого доступа к `Session` из кода агента нет (R19).

### 2. Вырезание подсистем (R18)

Удалено, а не расширено:

- `apps/figcraft-web` — веб-сборка;
- `apps/figcraft-server`;
- `plugins/` — SDK и примеры;
- задачи `wasm` и `plugins` в `xtask`, профиль `web-release` в `Cargo.toml`.

Итого 72 удалённых файла в коммите.

### 3. Идентичность пакета (R30)

- `ai.storyteller.figcraft*` → `s.design.bazarow*` по всему репозиторию; файлы иконок и
  упаковки переименованы.
- URL-схема: `figcraft://` → `design-s://` (включая процент-кодированный вариант и тесты).
- Папка настроек: `DESIGN-S`.
- MSI `UpgradeCode` = `DFDDE99B-0934-4DA0-89B9-A10C64F4E75B` — чтобы два продукта не
  ставились друг поверх друга.
- `Name`/`Manufacturer` в desktop-файле, metainfo, MSI и `build.rs` — `DESIGN-S` / `Bazarow`.

### 4. Linux без AppImage (R26)

- Ветка AppImage удалена из `packaging/linux/package.sh`; форматы по умолчанию — `deb rpm tar`.
- Удалены `packaging/linux/AppRun` и `packaging/linux/apprun-test.sh`.
- Остаются `.deb`, `.rpm`, `.flatpak`, `.tar.gz`.

### 5. CLI: команда `agent`

`figcraft-cli agent FILE "PROMPT" --base-url URL --model NAME` — один ход агента на документе
с сохранением результата. Ключ берётся только из `FIGCRAFT_AGENT_KEY`, в командной строке
его нет; без ключа — usage-ошибка до касания файла. `--window`, `--max-steps`,
`-o/--out`, `--journal` (строка на запрос в stderr). Описано в `docs/cli.md`.

---

## Чем проверено

Запускалось и прошло:

- `cargo fmt --all --check` — чисто.
- `cargo clippy -p figcraft-agent --all-targets --no-deps -- -D warnings` — чисто.
- `cargo clippy -p figcraft-cli --all-targets --no-deps -- -D warnings` — чисто.
- `cargo test -p figcraft-agent` — 95 модульных + 3 сквозных (`tests/end_to_end.rs`).
- `cargo test -p figcraft-cli` — 28 + 48.
- `cargo xtask layers` — ok (крейт `agent` добавлен на уровень 6).
- `cargo xtask assets` — ok.
- `cargo xtask docs` — ok.
- `cargo xtask parity` — 215/215 (100%).
- `cargo check --workspace --all-targets` — собирается.

Сквозной тест `tests/end_to_end.rs` проверяет цикл целиком без сети и окна: ответ модели →
tool-call → реальное изменение документа через `SessionHost` → результат в транскрипте →
завершение хода; плюс «исчезнувший узел → `not_found` с подсказкой» и «`manual_only`-скилл
не грузится сам».

Не запускалось / не считается пройденным:

- Полный `cargo test --workspace` не гонялся; `figcraft-ui-egui --lib` дал 1456 passed и 2
  падения (`guide_snap_tests::cmd_or_ctrl_suspends_guide_snapping`,
  `clipboard_fence_tests::a_synthetic_copy_shortcut_leaves_the_system_clipboard_alone`). Оба
  зависят от платформенного поведения ввода/буфера; в `clipboard_fence_tests.rs` из этого
  коммита только замена схемы в строке ссылки другого теста, `guide_snap_tests.rs` не менялся.
  Падения не разбирались — их надо проверить отдельно.
- Упаковка (deb/rpm/flatpak/MSI/dmg) не собиралась — только правки скриптов.
- Живой прогон агента против реального провайдера не делался: тесты используют скриптовый
  `Provider`.

---

## Что осталось (этапы R24 2–5)

1. **Панель агента в UI** (R22, R33): вкладка, транскрипт, стоп, откат хода, счётчик
   стоимости, присутствие агента на холсте; доступность — фокус, клавиатура, озвучка
   статуса.
2. **История и вложения** (R11, R12, R27.1–R27.2): сохранение прогонов, чипы вложений,
   изображения/PDF/DOCX, освобождение байтов после хода.
3. **Инструменты буфера, сети и браузера** (R5, R7): `clipboard_read/write`, `webfetch`,
   `websearch`, `asset_download`, `browser` через CDP.
4. **Проектный контекст** (R28): `DESIGN-S.md`, лимиты 6000/12000 символов, переписывание при
   компакции.
5. **Удаление остатков MCP** (R19): перенести нужное, убрать `crates/mcp` и подкоманду `mcp`,
   обновить `docs/mcp.md`.
6. **R23**: оставить в `crates/ui-egui/locales/` только `en.toml` и `ru.toml` и тест паритета
   ключей.

---

## Журнал

### 2026-11-28 — `da3ee3e`

- Создан крейт `figcraft-agent` со всеми модулями выше; 98 тестов, clippy и `xtask layers`
  зелёные.
- Вырезаны `figcraft-web`, `figcraft-server`, `plugins/`, задачи `wasm`/`plugins`.
- Идентичность переведена на `s.design.bazarow`; схема `design-s://`; MSI `UpgradeCode`
  зафиксирован.
- AppImage убран из упаковки Linux.
- Добавлена команда `figcraft-cli agent`, тест «без ключа — usage-ошибка».
- Коммит и пуш в `origin/main`.

### 2026-11-28 — исправление packaging-lint

- CI `Packaging lint` падал после смены идентичности (R30):
  - `install-policy.json` хранил старый `UpgradeCode`, а `check-install-policy.ps1` сверяет
    его с `.wxs` — обновлён на `DFDDE99B-0934-4DA0-89B9-A10C64F4E75B`.
  - Папка установки и ключ реестра `Software\FigCraft` переведены на `DESIGN-S`, чтобы новая
    копия не вставала поверх FigCraft и не наследовала его путь; политика, `.wxs` и `.wxi`
    согласованы.
  - Иконка MSI — `assets/app-icon/design-s.ico`; проверка ночного канала в `package.ps1`
    сравнивает `ProductName` с `DESIGN-S Nightly`.
  - AppStream: `developer id` был однословным и не проходил `developer-id-invalid`; теперь
    `io.github.mibazarow` (rDNS).
- Локально: JSON/XMLLint-разбор метаданных и сверка строк политики с `.wxs` — ок; PowerShell и
  `appstreamcli` на macOS не запускались, результат проверяется прогоном CI.

### 2026-11-28 — R19: MCP-сервер убран

- Удалён `crates/mcp` и подкоманда `figcraft-cli mcp`. Поверхность инструментов остаётся в
  агентском крейте, а внешняя программа управляет приложением через control-канал (R19).
- Публикация плагинов исполняет команду на обычной `Session`, без headless MCP-бэкенда.
- Документация приведена в соответствие: `docs/mcp.md` удалён, ссылки в `cli.md`,
  `control-protocol.md` и `architecture.md` убраны; раздел `window.figcraft` удалён вместе с
  веб-сборкой.

### 2026-11-28 — R23: только английский и русский

- В `crates/ui-egui/locales/` остались `en.toml` и `ru.toml`; остальные 25 каталогов удалены.
- Добавлены 36 недостающих русских строк, чтобы `[ui]` совпадал с английским ключ в ключ.
- Тесты: `only_english_and_russian_are_shipped`, `english_and_russian_share_every_key`,
  `unknown_languages_fall_back_to_english`, `right_to_left_is_detected_from_the_tag`,
  `russian_fills_placeholders_and_missing_keys_read_english`; устаревшие тесты выбора среди
  удалённых каталогов сняты.
- Добавлен `docs/translating.md` (en/ru, паритет ключей, как добавить строку).
