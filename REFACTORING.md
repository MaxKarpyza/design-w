# REFACTORING.md — проход по скиллу refactoring

Режим: **safe-refactor** (поведение заморожено), автономно. Базовая линия: `cargo xtask ci` =
exit 0 на HEAD `8d58c82`, дерево чистое. Отчёт честно разделяет сделанное и несделанное.

## Метрики «до»

| Метрика | Значение |
|---|---|
| Rust-файлов / строк | 1302 / 399 399 |
| Крупнейшие крейты | engine 146 889, ui-egui 102 638, format 42 838, doc 16 880, render 15 851 |
| `TODO`/`FIXME` в `.rs` | 0 |
| `#[allow(...)]` | 38 (в основном тестовые denies и cfg-зависимый `unused_mut`) |
| Отладочный мусор (`dbg!`, `todo!`, `unimplemented!`) | 0 |
| `println!/eprintln!` вне тестов и build.rs | 0 |
| Закоммиченные `.DS_Store`, `*.bak`, `*.orig`, `*.rej` | 0 |
| Найденные секреты (ключи, токены, private key) | 0 |
| Скрипты без `set -e` | 8 (см. F3) |
| Инструменты jscpd / tokei / cargo-audit / cargo-udeps | отсутствуют — **не измерялись** |

### Метрики «после»

| Метрика | До | После |
|---|---|---|
| Rust-файлов | 1302 | 1303 (`hash.rs`) |
| Строк Rust | 399 399 | 399 364 (−35) |
| `crates/agent` | 6627 | 6601 (−26) |
| `#[allow(...)]` | 38 | 36 (две заглушки удалены) |

## Сделано

### Батч 1 — агентский крейт и две заглушки в движке (`beaeadc`)

- `crates/agent/src/hash.rs` (новый): один FNV-1a вместо трёх копий цикла —
  `journal::fingerprint`, `files::fnv`, ключ файла и отпечаток документа в `history`.
- `session_host.rs`: ручной base64 (18 строк) заменён на workspace-крейт `base64`;
  тест самодельного энкодера удалён (крейт тестируется сам).
- Удалён мёртвый `ContentPart` (только объявление и ре-экспорт) и обёртка
  `render_design_state` (только пересылка).
- Из `crates/agent/Cargo.toml` убраны неиспользуемые `design-w-geom` и `log`.
- Удалены две заглушки с `#[allow(dead_code)]`: `fn unused` в
  `crates/engine/src/cmd/view.rs` и `crates/engine/src/canvas/tools/handles.rs`, вместе с
  осиротевшими импортами.
- Итог: 48 вставок / 82 удаления.

### Батч 2 — мёртвый вариант и дубль проверки

- `crates/agent/src/net.rs`: удалён недостижимый `NetError::Unresolvable` (никогда не
  конструировался) и его ветка в `session_host`; убран дубль проверки `172.16.` (диапазон
  `172.16–31` уже покрывает его).
- `.gitignore`: `proptest-regressions/` (артефакт прогонов, не код).

### Security-триаж (фаза 5, по всему воркспейсу)

- `unsafe` в коде нет (workspace запрещает; совпадения — слова в комментариях и строковые
  константы).
- Секретов в репозитории нет; `.env`/credential-файлы не отслеживаются.
- Внешние процессы: `Command::new` вызывается только с фиксированными программами
  (`open`, `explorer`, `xdg-open`, `gsettings`, `defaults`); аргументы передаются списком, без
  shell, пользовательский путь — аргумент, не строка команды.
- В shell-скриптах нет `eval`/`exec`; `chmod 755` — только на бинарники в staging.
- `http://` допускается осознанно: локальные endpoint'ы live-сессий и настраиваемый профиль
  провайдера (`profiles.rs:63`); секретов в URL не логируется (`Secret` маскируется).
- Аудит зависимостей (`cargo audit`) не запускался: инструмент отсутствует — не выдумываю
  результат.

### Гигиена по всему репозиторию (проверено, чисто)

`dbg!`, `todo!`, `unimplemented!`, отладочные печати в библиотечном коде, TODO/FIXME,
секреты, резервные копии и мусорные файлы — не найдено. Форматирование и clippy на уровне
проекта (`-D warnings`) зелёные.

## Найдено, не тронуто

### F1. `html_to_text` может проглотить текст между `<style>` и более поздним `<script>`
- where: `crates/agent/src/net.rs:174`
- what: закрывающий тег выбирается через `rest.split_once("<script")` без учёта того, какой
  тег открыл блок; при `<style>…</style><p>текст</p><script>…` поиск идёт до `</script>`.
- why it matters: часть содержимого страницы не попадёт в контекст модели — тихая потеря
  данных.
- proposed fix: выбирать `end_tag` по фактически совпавшему префиксу (`strip_prefix` каждого
  тега), и добавить тест с текстом между блоками.
- priority: high
- blocks refactoring: no (это фикс поведения, вынесен отдельно)

### F2. `find_by_fingerprint` прекращает поиск на первом пустом файле истории
- where: `crates/agent/src/history.rs:188`
- what: `?` на «последней непустой строке» выходит из всей функции, а не пропускает файл.
- why it matters: один усечённый/пустой `.jsonl` скрывает совпадение в других файлах.
- proposed fix: `continue` вместо `?` при отсутствии строки.
- priority: low
- blocks refactoring: no

### F3. Packaging-скрипты без `set -euo pipefail`
- where: `packaging/env.sh`, `packaging/linux/{flatpak-bundle,flatpak-oci,package,postinst}.sh`,
  `packaging/macos/{import-cert,package,verify}.sh`
- what: ошибка середины скрипта не останавливает сборку/подпись.
- why it matters: релизный артефакт может собраться частично и уйти дальше как успешный.
- proposed fix: добавить `set -euo pipefail` и проверить каждый скрипт на реальном релизе;
  это меняет поведение при ошибках, поэтому не в этом проходе.
- priority: medium
- blocks refactoring: no

### F4. Pedantic-подсказки clippy (не уровень проекта)
- where: `crates/agent` (4× `map_or`, 3× `unused self`, 5× pass-by-value, `#[must_use]`)
- what: стилевые улучшения сверх настроенного `-D warnings`.
- why it matters: шум, не ошибки; проект держит планку default clippy.
- proposed fix: брать по одному в обычных изменениях, не массовым диффом.
- priority: low
- blocks refactoring: no

### F5. Публичный мёртвый код не измерен
- where: весь воркспейс
- what: `cargo-udeps`/`cargo-machete` не установлены; приватный мёртвый код компилятор уже
  отсекает, публичные `pub`-элементы без вызовов не проверялись.
- why it matters: возможны неиспользуемые публичные API, но удаление требует проверки внешних
  потребителей.
- proposed fix: `cargo install cargo-udeps` (nightly) или `cargo machete`, отдельным проходом.
- priority: low
- blocks refactoring: no

### F6. `crates/collab`, `crates/collab-net`, `crates/plugin`, `engine/src/sharing`
- where: см. R18
- what: подсистемы помечены к удалению по ТЗ; рефакторить их — трата работы.
- why it matters: изменения там исчезнут вместе с кодом.
- proposed fix: вырезать по R18, а не чистить.
- priority: medium
- blocks refactoring: no

## Прогресс (ledger)

| Область | Статус | Комментарий |
|---|---|---|
| `crates/agent` (мой код) | done | батчи 1–2, тесты и полный гейт зелёные |
| `crates/engine` | partial | только две заглушки; глубокий проход не делался (146k строк, R18-части) |
| `crates/ui-egui` | not started | 102k строк; проверены только гигиенические сканы |
| `crates/format`, `doc`, `render`, `text`, `svg`, `layout` | not started | без отдельного behavioral baseline |
| `crates/collab*`, `plugin`, `sharing` | skipped | к удалению по R18 |
| `apps/*`, `xtask`, `packaging` | partial | сканы гигиены; F3 не чинился |
| Тесты/фикстуры | not started | не рефакторились |

## Что проверять руками

- `cargo xtask ci` после каждого батча (запускался, зелёный).
- Для F1 — пример страницы с `<style>`, текстом и `<script>` после него.
- Для F2 — каталог истории с пустым `.jsonl` и валидным файлом с тем же отпечатком.

## Что осталось

- Глубокий проход по `engine` и `ui-egui` — отдельными сессиями, по областям, с baseline на
  каждую.
- F1/F2 — отдельными фиксами поведения (не в refactoring-батче).
- F3 — после проверки релизных скриптов.
- Инструменты дублирования/сложности/аудита зависимостей не установлены; цифры не выдуманы.

### F7. Два upstream-теста флакуют под нагрузкой
- where: `crates/ui-egui/src/canvas/wheel_zoom_tests.rs:166`,
  `crates/render/src/retained_edit_tests.rs:127`
- what: при запущенном приложении (GPU/CPU заняты) Ctrl+wheel-тест и retained-render тест
  изредка падают; начисто и поодиночке проходят.
- why it matters: полный гейт может краснеть без изменения кода.
- proposed fix: изолировать от общего состояния/ресурсов или пометить как требующие
  последовательного запуска; это поведение тестов, не продукта.
- priority: low
- blocks refactoring: no

