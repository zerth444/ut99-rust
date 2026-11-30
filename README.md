# UT99 на Rust

Порт Unreal Tournament 1999 для Windows x64. Клиент написан на Rust и загружает карты, модели, анимации, текстуры и звук из оригинальной установки GOTY. Игровые данные и готовые сборки в репозиторий не входят.

Код проекта распространяется по [лицензии MIT](LICENSE). Права на оригинальные ресурсы Unreal Tournament принадлежат их правообладателям.

## Скачать и играть

Скачайте `UT99-Rust-Windows-x64.exe` со страницы релиза и запустите на Windows 10 или 11 (x64). На первом запуске подтвердите условия Epic Games. Клиент скачает и распакует данные GOTY из источников, указанных OldUnreal, установит декодер музыки и откроет главное меню. Понадобится интернет и около 2 ГБ свободного места. При следующих запусках клиент использует сохранённые файлы из `%LOCALAPPDATA%\UT99 Rust\GOTY`. [Скачать релиз](https://github.com/zerth444/ut99-rust/releases/latest) · [Источники OldUnreal](https://www.oldunreal.com/downloads/unrealtournament/full-game-installers/)

## Скриншоты

![Facing Worlds — пламя факелов и отражения на полу базы](docs/screenshots/facing-worlds-base.png)

![Facing Worlds — вид на башню и планету с моста](docs/screenshots/facing-worlds-tower.png)

## Текущее состояние

В меню **New Game** можно выбрать карту и запустить локальный матч с ботами. Доступны Deathmatch, Team Deathmatch, Capture the Flag, Domination, Assault и Last Man Standing. В **Tournament** есть тренировки и турнирные ветки Deathmatch, CTF и Assault.

Клиент использует Direct3D 11. В **Settings → Video** можно настроить разрешение, полноэкранный режим, VSync и MSAA. Порт ещё в работе. Поведение ботов, эффекты и сценарии отдельных карт могут отличаться от GOTY. Сетевая игра и полная совместимость с UnrealScript остаются в работе.

## Сборка и запуск

Понадобятся стабильный Rust MSVC x64, Visual Studio Build Tools с компонентами C++ и Windows SDK, а также установленная Unreal Tournament GOTY.

Из корня репозитория выполните в PowerShell:

```powershell
cargo +stable-x86_64-pc-windows-msvc build --locked --release
```

Затем скопируйте клиент в корень своей установки GOTY, где находятся папки `Maps`, `System`, `Textures`, `Sounds` и `Music`. Ниже пример для установки в `local/goty`. Открывайте `UT99 Port.exe` напрямую. Он запускает главное меню игры.

```powershell
Copy-Item -LiteralPath '.\target\release\ut99-rust.exe' -Destination '.\local\goty\UT99 Port.exe'
& '.\local\goty\UT99 Port.exe'
```

Для музыки разместите 64-битную `libopenmpt.dll` и её зависимости рядом с EXE. [Загрузки libopenmpt](https://lib.openmpt.org/libopenmpt/)

Для запуска без звука передайте `--nosound`. Чтобы запустить клиент прямо из каталога сборки, укажите путь к карте:

```powershell
& '.\target\release\ut99-rust.exe' --nosound play '.\local\goty\Maps\DM-Deck16][.unr'
```

Остальные команды, включая прямой запуск матча, просмотр карты и экспорт BMP, перечислены в `ut99-rust.exe --help`.

Для трансляции выберите окно **UT99 Rust** в источнике OBS **Захват игры**. При переключении между окном и полноэкранным режимом через F11 игра сохраняет то же окно.

## Управление в матче

| Клавиши | Действие |
| --- | --- |
| WASD и мышь | Движение и обзор |
| ЛКМ / ПКМ | Основной / альтернативный огонь |
| Пробел | Начать матч во время предстартового облёта или прыгнуть в матче |
| 1–0 / колесо мыши | Выбрать оружие |
| Tab | Показать таблицу счёта |
| Esc | Открыть меню. **Resume** продолжает матч, **Main Menu** возвращает в главное меню |
| Enter после матча | Реванш или следующий этап турнира |
| F3 / F11 | Показать FPS / переключить полноэкранный режим |

Настройки сохраняются в `UT99-Rust.ini` рядом с каталогом `Maps`.
