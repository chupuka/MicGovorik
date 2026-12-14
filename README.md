<div align="center">

# MicGovorik

**Реалтайм DSP-процессор голоса и саундпад для Windows 11 на чистом Rust**

[![Rust](https://img.shields.io/badge/Rust-000000?style=for-the-badge&logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![Windows 11](https://img.shields.io/badge/Windows%2011-0078D6?style=for-the-badge&logo=windows11&logoColor=white)](https://www.microsoft.com/windows/windows-11)
[![GitHub Release](https://img.shields.io/github/v/release/chupuka/MicGovorik?style=for-the-badge)](https://github.com/chupuka/MicGovorik/releases/tag/v0.5.0)
![Zero-Allocation Audio](https://img.shields.io/badge/Zero--Allocation-Audio-E53935?style=for-the-badge)

</div>

![MicGovorik Demo](assets/demo.gif)

MicGovorik превращает обычный микрофон в студийный сигнал для Discord, OBS, игр и стримов: чистый голос с шумоподавлением и компрессией, точный параметрический эквалайзер, творческие эффекты, автотюн-синтезатор голоса и саундпад с мемами — в одном лёгком нативном окне без лишних сервисов.

## Ключевые возможности

### Студийный голосовой тракт — 48 кГц / 10 мс

- Шумоподавление **RNNoise**, фильтр высоких частот, **Noise Gate**, **AGC** и компрессор с живой индикацией **Gain Reduction**.
- Калибровка микрофона с автоматическим подбором усиления, порога гейта и шумоподавления; калиброванный профиль можно привязать к устройствам и пресеты не будут ломать уровень.
- Пресеты голоса и «рофл»-пресеты, горячие клавиши переключения пресетов и мягкий лимитер на выходе.
- Аудиопоток построен вокруг lock-free колец и предвыделенных буферов: в cpal-коллбэках нет блокировок, аллокаций и логирования.

### 5-полосный параметрический EQ в стиле FL Parametric EQ 2

- Точная АЧХ считается по тем же **RBJ-биквад коэффициентам**, которые работают в DSP-тракте, поэтому кривая на экране совпадает со звучанием.
- Цветные перетаскиваемые маркеры полос, сброс по двойному клику и настройка добротности **Q через Ctrl + колесо мыши**.
- Колесо мыши меняет параметры только при зажатом **Ctrl** — обычная прокрутка окна ничего случайно не крутит.

### Эффекты и Voice-to-Synth

- **Distortion / Waveshaper** с несколькими режимами волны и Drive/Mix.
- **Bitcrusher**: биты и даунсэмпл для ретро-артефактов.
- **Pitch Shifter** и **Ring Modulator** для роботов, демонов и космических голосов.
- **Reverb** с размером комнаты и затуханием.
- **Voice-to-Synth**: трекинг высоты голоса с гейтом по RMS и уверенностью, жёсткий Auto-Tune на питч-шифтер и четыре тембра в духе FL — **3xOsc**, **Sakura**, **Biohazard** и **8-Bit**. Корневую ноту можно задавать виртуальной октавной клавиатурой.

### Саундпад 4×4 и поиск MyInstants

- 16 пэдов с цветами, режимами запуска, choke-группами, глобальными хоткеями и мониторингом в наушники.
- Встроенный поиск мемов **MyInstants**: теги быстрого поиска, бесконечная догрузка страниц, скачивание в пэд в один клик.
- Длительность треков определяется в фоне по заголовку MP3 (`Range`-запрос на первые 16 КБ, Xing/битрейт) и показывается бейджем на карточке результата.
- Предпрослушка с кнопкой Play/Stop и визуальным прогрессом прямо внутри карточки трека: красная заливка и линия прогресса показывают, сколько звука осталось.

### Нативный Rust UI

- Рендер на **eframe/egui (glow)** с процедурным GLSL-шейдером жидкого фона и тонким плёночным зерном.
- Адаптивный троттлинг GPU: ~60 FPS в фокусе, ~18 FPS без фокуса и 0 FPS в системном трее.
- Компактный пульт слева и раскрывающийся DSP-рэк справа: «Тракт и динамика», «Тембр (EQ)», «Эффекты и синтез».
- Монохромная иконка со студийным красным акцентом в окне, трее и `.exe`; в трее статус подсвечивается цветом (активен / bypass / заглушён).

## Галерея

<table>
  <tr>
    <td width="33%"><img src="assets/preview_main.png" alt="Главный экран MicGovorik: спектр, микшер, саундпад и тракт"></td>
    <td width="33%"><img src="assets/preview_eq.png" alt="Вкладка Тембр: 5-полосный параметрический эквалайзер"></td>
    <td width="33%"><img src="assets/preview_fx.png" alt="Вкладка Эффекты и синтез: Distortion, Bitcrusher, Pitch Shifter, Reverb и Voice-to-Synth"></td>
  </tr>
  <tr>
    <td align="center">Главный экран</td>
    <td align="center">Тембр (EQ)</td>
    <td align="center">Эффекты и синтез</td>
  </tr>
</table>

## Быстрый старт и настройка Discord

1. Скачайте готовый `micgovorik.exe` из релиза [v0.5.0](https://github.com/chupuka/MicGovorik/releases/tag/v0.5.0) или откройте страницу [GitHub Releases](https://github.com/chupuka/MicGovorik/releases).
2. Установите виртуальный аудиокабель **VB-CABLE** с официальной страницы [vb-audio.com/Cable](https://vb-audio.com/Cable/). MicGovorik сам найдёт устройство `CABLE Input` при запуске. Если кабеля нет, статус и кнопки «Скачать» / «Обновить устройства» лежат в окне настроек (шестерёнка в шапке; красный кружок на шестерёнке подскажет, что есть уведомление).
3. В шапке MicGovorik выберите микрофон слева и устройство вывода **CABLE Input** справа. Для мониторинга в наушниках включите «Прослушку» и выберите реальные наушники в карточке микшера.
4. В Discord откройте **Настройки → Голос и видео** и выберите вход **CABLE Output**.

Маршрут сигнала:

```text
Микрофон → MicGovorik → CABLE Input → (VB-CABLE) → CABLE Output → Discord
```

Альтернатива для продвинутых: вместо VB-CABLE можно выбрать виртуальный выход **VBAN** и отправлять голос в Voicemeeter.

## Сборка из исходников

Нужны Windows 11 и актуальный stable Rust:

```powershell
git clone https://github.com/chupuka/MicGovorik.git
cd MicGovorik
cargo build --release
```

Готовый бинарник появится в `target\release\micgovorik.exe`. Для проверки тестов:

```powershell
cargo test
```

## Под капотом

- **UI/рендер:** Rust, eframe/egui 0.38 (glow), процедурный GLSL-фон, системный трей на `tray-icon`/`muda`.
- **Аудио:** cpal/WASAPI (Exclusive с откатом в Shared), VBAN/UDP для Voicemeeter, блоки по 480 сэмплов @ 48 кГц.
- **DSP:** RNNoise, каскады biquad, компрессор/гейт/AGC, FFT-спектр на `rustfft`, декодирование MP3/WAV/OGG/FLAC через `symphonia`.
