# omnifetch

![omnifetch](docs/images/banner-table.svg)

[English](README.md)

omnifetch собирает сведения о системе Linux и выводит их компактной таблицей в терминале, в JSON, SVG или HTML. Программа написана на Rust. В реестре 86 модулей: система и загрузка, рабочий стол и терминал, оборудование, периферия, сеть, накопители и пользовательский вывод. В сборке одна внешняя зависимость, `libc`.

## Возможности

![Возможности omnifetch](docs/images/banner-feature-grid.svg)

- Таблица с темами, градиентами, рамкой, значками Nerd Font и подписями строк на русском или английском.
- Вывод JSON для скриптов, экспорт в SVG и HTML для публикации снимка.
- ASCII-логотипы дистрибутивов, картинки в терминалах с протоколом Kitty или iTerm2 и запасной текстовый вариант.
- Встроенные пресеты `minimal`, `hardware`, `detailed`, `fastfetch` и другие, а также пользовательские файлы пресетов в каталоге конфигурации.
- Конфигурация в подмножестве TOML: шаблоны значений, полосы прогресса, условные блоки и настройки единиц измерения.
- Сессионный кэш в `/dev/shm`, сетевые модули только с флагом `--network` и маскировка `--privacy` для снимков экрана.

Модули читают локальные интерфейсы ядра и системные файлы. Сеть нужна только модулям `publicip` и `weather`. Без `--network` запросы не отправляются, но свежее значение из кэша всё равно может попасть в вывод. Ограничения кэша и приватности описаны в разделе [Конфигурация](docs/ru/configuration.md).

## Сборка и запуск

```sh
cargo build --release
./target/release/omnifetch
```

Статическая сборка с musl и флаги для конкретного процессора разобраны в разделе [Сборка](docs/ru/building.md). Полный замер процесса делает C-харнесс из раздела [Замеры](docs/ru/benchmarking.md).

## Примеры запуска

```sh
omnifetch
omnifetch --preset minimal
omnifetch --json
omnifetch -m os,memory,disk
omnifetch --theme nord --logo mini
omnifetch --network -m localip,publicip,weather
omnifetch --privacy
omnifetch --config ~/.config/omnifetch/config.toml --check-config
```

Полный список флагов выводит `omnifetch --help`. Команды `omnifetch --list-modules`, `--list-presets` и `--list-themes` показывают доступные идентификаторы, пресеты и палитры.

## Конфигурация

Необязательный файл настроек лежит в `~/.config/omnifetch/config.toml`. Другой файл выбирают через `$OMNIFETCH_CONFIG`, `$XDG_CONFIG_HOME` или флаг `--config`. Минимальный пример:

```toml
modules = [title, separator, os, kernel, memory, disk, colors]

[style]
theme = nord

[format]
memory = "{used} / {total} {bar} {pct}%"
```

При неверном значении программа пишет предупреждение и берёт значение по умолчанию. Проверить файл без сбора данных можно командой `--check-config`, а вывести пример шаблона в стандартный вывод командой `--gen-config -`.

## Документация

| Документ | Содержимое |
| --- | --- |
| [Конфигурация](docs/ru/configuration.md) | Поиск файла, синтаксис, параметры, сеть, единицы, кэш и приватность |
| [Шаблоны](docs/ru/templates.md) | Выражения, фильтры, полосы, условия, арифметика и проверка |
| [Пресеты](docs/ru/presets.md) | Встроенные наборы, пользовательские файлы, порядок выбора и слияние |
| [Сборка](docs/ru/building.md) | Обычная и статическая сборка, проверки и замеры |
| [Замеры](docs/ru/benchmarking.md) | C-харнесс запуска, сверка stdout и `--timing` |

Документация на английском языке находится в [docs/en/](docs/en/configuration.md).
