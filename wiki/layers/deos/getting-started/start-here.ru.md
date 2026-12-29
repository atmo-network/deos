---
type: getting-started
title: С чего начать
description: Сборка и проверка среды исполнения DEOS из исходников и ограничения запуска сети.
locale: ru
canonical_page_id: start-here
translation_of: start-here.en.md
translation_status: localized
available_locales:
  - en
  - ru
sources:
  - resource: ../../../../README.md
  - resource: ../../../../docs/deos/framework-distribution.en.md
  - resource: ../../../../web-client/README.md
  - resource: ../../../../scripts/README.md
status: stable
audience: newcomer
tags:
  - onboarding
  - getting-started
  - validation
related:
  - DEOS за 60 секунд
  - Создание форка DEOS
  - Трёхуровневая проверка
---

# С чего начать

Из исходников можно собрать и проверить эталонную среду исполнения без локальной ретрансляционной цепи и веб-клиента. Запуск сети — отдельная задача оператора.

## Собрать среду исполнения и проверить метаданные

На Linux x86-64 установите системные инструменты, указанные в исходной поставке. Из её корня сначала запустите проверку исходников, затем соберите Wasm для разработки и экспортируйте метаданные.

```bash
./scripts/setup-environment.sh framework
DEOS_TEST_PROFILE=release DEOS_TEST_TIMEOUT_MINUTES=60 \
  ./scripts/validate-local.sh framework
./scripts/03-build-runtime.sh --output "$PWD/deos-development.wasm"
./scripts/export-papi-metadata.sh \
  --wasm "$PWD/deos-development.wasm" --output "$PWD/deos.scale"
```

Укажите новый выходной файл Wasm. Скрипт обращается к API метаданных выбранного Wasm, проверяет побайтовое совпадение и не подменяет результат метаданными нативной сборки. На выходе — Wasm для разработки и его метаданные. Этот артефакт не допущен к запуску сети.

## Почему запуск сети отключён

При переводе из ретрансляционной цепи основная сумма может не дойти до получателя, а сообщения соседних парачейнов могут застрять в очереди. Wasm для разработки предназначен для локальных проверок, не для развёртывания. В архиве исходников нет скриптов запуска сети. Даже в полном репозитории скрипт 05 отказывает в запуске с готовой спецификацией цепи или в диагностическом режиме.

Чтобы проверить это ограничение без запуска узлов, выполните `./scripts/network-assurance-local.sh --self-test` в полном репозитории.

## Открыть необязательный веб-клиент

В полном репозитории можно отдельно запустить клиент для разработки. Сначала выберите в своём терминале закреплённые в репозитории версии Node и npm:

```bash
./scripts/setup-environment.sh client
npm --prefix web-client run papi:generate
npm --prefix web-client run dev
```

Клиент открывается и без сети. Для просмотра актуального состояния нужна доступная цепь с совместимыми метаданными.

## Связанные страницы

- [DEOS за 60 секунд](deos-in-60-seconds.ru.md)
- [Слой скриптов](../scripts-layer.ru.md)
- [Создание форка DEOS](../forking-deos.ru.md)
- [Трёхуровневая проверка](../three-layer-validation.ru.md)
