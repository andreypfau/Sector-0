# Sector-0 — Руководство по подключению ассетов класса `Shotgun`

Документ описывает контракт между программной платформой (`sector0_weapons`, `sector0_protocol`, `sector0_server`, `sector0_client`, Java `client`) и будущими художественными ассетами дробовиков (`.geo.json`, `.animation.json`, `.sector0.json`, текстуры, звуки и записи в `weapons_catalog.json`).

Эталонный тестовый профиль без финальных моделей и баланса лежит в [`assets/weapons/shotgun_test_profile.json`](../assets/weapons/shotgun_test_profile.json) — содержит три конфигурации:
- `shotgun_compact_test` — компактный дробовик с циклической по-патронной перезарядкой (`cyclic_shell`).
- `shotgun_heavy_test` — тяжёлый массивный боевой дробовик с выраженной инерцией и тяжёлой отдачей (`cyclic_shell`).
- `shotgun_magfed_test` — дробовик с коробчатым отъёмным магазином (`magazine`).

Ни один конкретный ID дробовика не захардкожен: сервер, протокол, 1P/3P-рендерер, отдача, вес и звуковые фолбэки полностью управляются полями каталога.

---

## 1. Обязательные и опциональные кости (`.geo.json`)

Все модели экспортируются в формате Bedrock Geometry (`format_version: "1.12.0"`), масштаб `32 u = 1 m` (`units_per_meter: 32.0`), ось `-Z` вперёд (к дульному срезу), `+Y` вверх, `+X` влево от стрелка (клиент автоматически зеркалирует X при загрузке).

### Обязательная иерархия костей

| Кость | Родитель | Назначение |
| --- | --- | --- |
| `weapon_body` | *(корень)* | Главная рама оружия; задаёт глобальное движение корпуса в анимациях. В `fire`/`fire_ads` её трек пропускается при `suppress_clip_recoil: true`, чтобы не суммироваться с процедурным `RecoilSolverState`. |
| `receiver` | `weapon_body` | Ствольная коробка; используется также в проверке near-plane клиппинга в 1P. |
| `hand_right_ik` | `weapon_body` | Целевая точка правой кисти (рукоять / шейка приклада / работа с затвором). |
| `hand_left_ik` | `weapon_body` | Целевая точка левой кисти (цевьё / помпа / подача патронов в окно заряжания). Наличие позиционных ключей активирует `drives_left_wrist` и отключает процедурный фолбэк руки. |
| `muzzle_point` | `weapon_body` | Точка дульного среза (вспышка, свет, трассер). |
| `eject_port` | `weapon_body` | Окно выброса гильз (`CasingKind::Shotgun12g`). |
| `sight_iron_aim` | `weapon_body` | Точка прицельной линии открытого прицела (мушка/планка) для точного центрирования ADS без оптики. |
| `slot_optic` | `weapon_body` | Крепление прицелов (`slot_interfaces.optic`). |
| `slot_muzzle` | `weapon_body` | Крепление дульных насадок / чоков / глушителей (`slot_interfaces.muzzle`). |
| `slot_underbarrel` | `weapon_body` | Подствольный слот (`slot_interfaces.underbarrel`). |
| `slot_tactical_side` | `weapon_body` | Боковой тактический блок ЛЦУ/фонарь (`slot_interfaces.tactical_side`). |
| `slot_mag` | `weapon_body` | Слот коробчатого магазина (`magazine`) **или** узел окна заряжания / анимированного патрона (`cyclic_shell`). |

### Опциональные функциональные кости

| Кость | Родитель | Назначение |
| --- | --- | --- |
| `pump_forend` / `forend_pump` | `weapon_body` | Подвижное цевьё помповых дробовиков (анимируется в `fire`, `reload_empty_start`, `reload_end`). |
| `bolt_carrier` / `charging_handle` | `weapon_body` | Подвижный затвор и рукоять взведения (в полуавтоматах получает процедурный откат `bolt_kick_m` при выстреле; в `reload_empty_start` / `reload_end` анимируется клипом). |
| `loading_gate` / `shell_lifter` | `weapon_body` | Лоток подачи патронов (поднимается/утапливается при вставке гильзы в `reload_loop`). |
| `shell_in_hand` | `hand_left_ik` или `weapon_body` | Визуальная 12g-гильза в руке на время `reload_loop` / `reload_empty_start` (масштабом `0` вне фазы подачи). |
| `slot_mag_extra` | `weapon_body` | Вторая магазинная кость для моделей с `reload_profile.kind = "magazine"` (взаимоисключающая видимость `scale` с `slot_mag`). |
| `fire_selector` | `weapon_body` | Предохранитель/переводчик (поворачивается при `fire_mode_auto`). |
| `irons_rear`, `irons_front` | `weapon_body` | Складные механические прицельные (автоматически скрываются при установленной оптике). |
| `camera` | *(корень)* | Кость-аниматор тонкого сопровождения 1P-камеры (`rotation` в градусах; клиент сглаживает, масштабирует `0.52x` и ограничивает `±2.4°`). |

> **Java-совместимость (`WeaponAnimationGraphTest`):** если модель подключается в оба клиента, для стандартных магазинных клипов сохраняйте опциональные группы `right_arm_root`, `right_forearm`, `left_arm_root`, `left_forearm` при необходимости старых тестов, при этом в Rust-клиенте 1P и 3P руки полностью ведутся по `hand_left_ik` и `hand_right_ik`.

---

## 2. Названия клипов (`.animation.json`)

Формат файла: Bedrock Animation (`format_version: "1.8.0"`).

### Циклическая перезарядка (`reload_profile.kind = "cyclic_shell"`)

| Имя клипа | Фаза протокола (`WeaponStateSync` / `0x39`) | Требования к геометрии и стыкам |
| --- | --- | --- |
| `reload_start` | `RELOAD_PHASE_CYCLIC_START` (`3`) / `BODY_ACTION_RELOAD_START` (`27`) | Плавный вход из `idle` (время `0.0` = нулевые смещения) в позицию подачи патронов (время `length_s` = **точная стартовая поза `reload_loop`**). |
| `reload_empty_start` | `RELOAD_PHASE_CYCLIC_EMPTY_START` (`4`) / `BODY_ACTION_RELOAD_EMPTY_START` (`28`) | Вход из `idle` с сухим патронником: открывание затвора / вброс 1-го патрона в окно выброса + досылание (при `empty_start_loads_chamber: true`), затем перевод в **точную стартовую позу `reload_loop`**. |
| `reload_loop` | `RELOAD_PHASE_CYCLIC_LOOP` (`5`) / `BODY_ACTION_RELOAD_LOOP` (`29`) | Один цикл подачи (`shells_per_loop` патронов). **Критично:** поза на `t = 0.0` и `t = length_s` обязана быть строго идентичной! Клиент поверх добавляет детерминированную синусоидальную микро-вариацию по номеру повтора (`reload_cycle_index`, амплитуда `loop_variation_amp`), которая строго равна `0` на границах цикла. |
| `reload_end` | `RELOAD_PHASE_CYCLIC_END` (`6`) / `BODY_ACTION_RELOAD_END` (`30`) | Выход из позы `reload_loop` (`t = 0.0`) обратно в боевое `idle` (`t = length_s` строго нули). Для `empty_start_loads_chamber: false` сюда кладётся финальное передёргивание помпы/затвора. |
| `reload_cancel` | `RELOAD_PHASE_CYCLIC_CANCEL` (`7`) / `BODY_ACTION_RELOAD_CANCEL` (`31`) | Ускоренный чистый выход из позы `reload_loop` (`t = 0.0`) обратно в `idle` (`t = length_s` строго нули) при отмене (`ACTION_RELOAD_CANCEL` или прерывании выстрелом ЛКМ). |

### Обычная магазинная перезарядка (`reload_profile.kind = "magazine"`)

| Имя клипа | Фаза протокола | Назначение |
| --- | --- | --- |
| `reload_tactical` | `RELOAD_PHASE_TACTICAL` (`1`) / `BODY_ACTION_RELOAD_TAC` (`4`) | Смена неполного коробчатого магазина при патроне в патроннике. |
| `reload_empty` | `RELOAD_PHASE_DRY` (`2`) / `BODY_ACTION_RELOAD_DRY` (`5`) | Полная смена магазина + взведение затвора / сброс задержки. |

### Общие клипы оружия

| Имя клипа | Обязательность | Назначение |
| --- | --- | --- |
| `idle` | Обязательно | Базовая стойка (нулевые позы). |
| `draw` | Обязательно | Доставание (масштабируется `handling_feel.equip_speed_mult`). |
| `put_away` | Рекомендуется | Убирание оружия (масштабируется `handling_feel.equip_speed_mult`). |
| `fire`, `fire_ads` | Рекомендуется | Анимация внутренних узлов (помпа, затвор, спуск). При `visual_recoil.suppress_clip_recoil = true` трек `weapon_body` в этих клипах **игнорируется** клиентом во избежание двойной отдачи с `RecoilSolverState`. |
| `inspect` | Опционально | Осмотр (`Y`); требует треков `weapon_body`, `hand_left_ik`, `hand_right_ik` для перехвата управления. |
| `melee_bash` | Опционально | Удар прикладом (`V`). |
| `land_soft`, `land_heavy` | Опционально | Реакция оружия при приземлении (дополнительно масштабируется `handling_feel.landing_dip_mult`). |

---

## 3. Поддерживаемые звуковые события (`sound_effects`)

События прописываются в `sound_effects` внутри клипа по таймкоду в секундах (`"0.22": { "effect": "shell_in" }`).

| Имя `effect` | Рекомендуемый момент | Фолбэк-ресурс (до появления финальных звуков 12g) |
| --- | --- | --- |
| `reload_start` | Вход в позицию перезарядки (`reload_start`) | `weapon/tarkov_m4_draw.ogg` |
| `shell_in`, `shell_insert` | Момент защёлкивания патрона в трубку/лоток (`reload_loop`, `reload_empty_start`) | `weapon/mag_load_click.ogg` |
| `shell_drop`, `shell_eject` | Выброс / щелчок гильзы | `weapon/casing_556_bounce_1.ogg` |
| `pump_back` | Отвод цевья помпы или затвора назад | `weapon/awm_bolt_back.ogg` |
| `pump_forward`, `pump_close` | Досылание цевья/затвора вперёд | `weapon/awm_bolt_close.ogg` |
| `reload_end`, `reload_cancel` | Завершение / прерывание цикла перезарядки | `weapon/selector_click.ogg` |
| `mag_release`, `mag_out`, `mag_in`, `mag_slap` | Для коробчатых дробовиков (`magazine`) | Штатная таблица магазинных звуков |
| `bolt_back`, `bolt_forward`, `bolt_close`, `bolt_release` | Работа затвора / затворной задержки | Штатная таблица звуков затвора |

При отсутствии авторских `sound_effects` в клипе клиент автоматически проигрывает фазовый фолбэк при каждой смене `(phase, cycle_index)` от сервера (включая каждый повтор `reload_loop`).

---

## 4. Параметры конфигурации каталога (`weapons_catalog.json`)

Все поля опциональны для старых винтовок (`#[serde(default)]`) и валидируются при загрузке (`WeaponCatalog::load_from_json`).

### Класс оружия
- `"weapon_class": "shotgun"` — выделенный `WeaponClass::Shotgun` (wire `weapon_kind = 6`, 12g-гильза `CasingKind::Shotgun12g`, отдельная поза от бедра, широкоугольная вспышка и баллистическая дистанция звука).

### `reload_profile` (`ReloadProfile`)
```json
"reload_profile": {
  "kind": "cyclic_shell",
  "start_s": 0.48,
  "empty_start_s": 0.78,
  "loop_s": 0.56,
  "end_s": 0.52,
  "cancel_s": 0.34,
  "shells_per_loop": 1,
  "empty_start_loads_chamber": true,
  "loop_variation_amp": 0.14,
  "allow_fire_interrupt": true
}
```
- `kind`: `"magazine"` (обычная целостная перезарядка) или `"cyclic_shell"` (циклическая по-патронная).
- `start_s`, `empty_start_s`, `loop_s`, `end_s`, `cancel_s`: серверные длительности каждой фазы (сек., валидация `0.05..=4.0`). Клиент подстраивает `reload_playback_rate` под реальный `reload_remaining_ms` сервера.
- `shells_per_loop`: число патронов, подтверждаемых сервером за 1 итерацию `reload_loop` (`1..=4`, например `2` для dual-load).
- `empty_start_loads_chamber`: если `true`, сервер подтверждает 1 патрон напрямую в патронник по окончании `reload_empty_start`; если `false`, первый патрон досылается из трубки в конце `reload_end`.
- `loop_variation_amp`: амплитуда детерминированной микро-вариации повторов `reload_loop` (`0.0..=0.25`).
- `allow_fire_interrupt`: разрешает прерывание активного цикла перезарядки нажатием огня (переводит сервер и клиент в фазу `reload_cancel` с сохранением всех уже подтверждённых патронов).

### `visual_recoil` (`VisualRecoilProfile`, опционально)
При наличии переводит `RecoilSolverState` в 3-фазный режим тяжёлого единичного импульса (не затрагивая существующие винтовки с `visual_recoil: null`):
```json
"visual_recoil": {
  "peak_time_s": 0.082,
  "main_return_s": 0.46,
  "residual_settle_s": 0.14,
  "model_kick_z_m": 0.104,
  "model_kick_pitch_deg": 13.8,
  "model_kick_yaw_deg": 3.1,
  "model_kick_roll_deg": 5.2,
  "asymmetry_bias": 0.42,
  "camera_pitch_mult": 1.38,
  "camera_recovery_fraction": 0.62,
  "camera_recovery_s": 0.40,
  "camera_vibration_mult": 0.14,
  "hand_lag_s": 0.048,
  "suppress_clip_recoil": true
}
```
- `peak_time_s`: время до пика импульса модели (`0.02..=0.25`, ориентир для дробовиков `0.060–0.090 s`).
- `main_return_s`: время основного тяжёлого возврата модели с лёгким просадным затуханием (`0.12..=1.20`, ориентир `0.35–0.50 s`).
- `residual_settle_s`: время остаточного гашения инерции (`0.03..=0.50`, ориентир `0.10–0.15 s`).
- `model_kick_{z_m, pitch_deg, yaw_deg, roll_deg}`: амплитуды движения модели в кадре (независимы от углов камеры).
- `asymmetry_bias`: постоянный направленный сдвиг асимметрии (`-1.0..=1.0`, например лёгкий увод вправо-вверх от плеча).
- `camera_pitch_mult`, `camera_recovery_fraction`, `camera_recovery_s`: вертикальная реакция камеры и скорость её мягкого возврата.
- `camera_vibration_mult`: множитель паразитной высокочастотной вибрации экрана (`0.0..=1.0`, рекомендуется `0.10–0.20`).
- `hand_lag_s`: временная задержка отклика кистей относительно импульса корпуса оружия (`0.0..=0.12`, рекомендуется `0.032–0.055 s`).
- `suppress_clip_recoil`: `true` — отключает применение трека `weapon_body` из клипов `fire`/`fire_ads`, исключая двойную отдачу.

### `handling_feel` (`HandlingFeelProfile`)
Все 7 множителей по умолчанию равны `1.0` (допустимый диапазон `0.4..=2.5`):
- `turn_inertia_mult` — инерция при поворотах камеры (`LookLag`) и боковой наклон при стрейфе.
- `pose_transition_mult` — скорость переходов между позами (ADS, бег/боевая стойка).
- `walk_bob_mult` — амплитуда покачивания при ходьбе.
- `sprint_motion_mult` — выраженность движения и крена при беге.
- `equip_speed_mult` — скорость доставания (`draw`) и убирания (`put_away`), синхронизирована с серверным `draw_lockout_s`.
- `landing_dip_mult` — просадка и отклик модели при приземлении.
- `post_action_return_mult` — скорость возврата после завершения/прерывания действий (перезарядка, ближний бой).

---

## 5. Протокол и синхронизация (Rust ↔ Java parity)

Сетевой формат `sector0:v1` сохраняет полную обратную совместимость:
- **`WeaponStateSync` (`0x30`), поле `reload_state: u8`**:
  - Биты `0..=2` (`reload_state & 0x07`): фаза (`0=IDLE`, `1=TACTICAL`, `2=DRY`, `3=CYCLIC_START`, `4=CYCLIC_EMPTY_START`, `5=CYCLIC_LOOP`, `6=CYCLIC_END`, `7=CYCLIC_CANCEL`).
  - Биты `3..=7` (`reload_state >> 3`): номер повтора цикла `cycle_index` (`0..=31`).
- **`PlayerBodyAnimSync` (`0x39`)**:
  - `action_kind`: `27=RELOAD_START`, `28=RELOAD_EMPTY_START`, `29=RELOAD_LOOP`, `30=RELOAD_END`, `31=RELOAD_CANCEL`.
  - `locomotion_flags` биты `12..=15` (`0xF000`): номер повтора `cycle_index & 0x0F` для синхронизации F5 и удалённых 3P-игроков.
- Сервер подтверждает каждый вложенный патрон (списание из пачки → запись в трубку/патронник) только по истечении серверного таймера этапа; при отмене или смене слота уже подтверждённые патроны сохраняются в NBT оружия без дублирования и потерь.

---

## 6. Требования к экспорту и проверке новых ассетов

1. **Файлы ассета в `assets/weapons/<weapon_id>/`:**
   - `<weapon_id>.geo.json` (Bedrock `1.12.0`, `32 u = 1 m`)
   - `<weapon_id>.animation.json` (Bedrock `1.8.0`, длительности клипов совпадают с `reload_profile.*` в каталоге)
   - `<weapon_id>.sector0.json` (якоря `muzzle_point`, `eject_port`, `hand_right_ik`, `hand_left_ik`, `slot_*`, `view_offset_m`, `view_rotation_deg`)
   - `<weapon_id>.png` (текстура)
2. **Контроль анимаций в Blockbench MCP:**
   - Запустить `analyze_animation` на 48 Hz для всех клипов перезарядки — должно быть `issue_count: 0`.
   - Проверить точное совпадение позы `reload_start` (конец) == `reload_empty_start` (конец) == `reload_loop` (начало и конец) == `reload_end` (начало) == `reload_cancel` (начало).
   - Убедиться, что `hand_left_ik` и `hand_right_ik` не выходят за пределы досягаемости рук в 1P и 3P (стоя, лёжа, при движении).
3. **Регистрация в production-каталоге (когда модель и баланс готовы):**
   - Добавить запись в `assets/weapons/weapons_catalog.json` (и сопутствующие трубы/магазины/коробки патронов).
   - Добавить переводы (`item.sector0.<id>`) и 2D-модель предмета для прохождения Java `CreativeInventoryParityTest`.
   - Обновить счётчик в `crates/sector0_weapons/tests/ballistics_and_ricochet.rs` при добавлении production-оружия.
   - Прогнать `cargo test -p sector0_weapons -p sector0_protocol -p sector0_server -p sector0_client` и `cd client && ./gradlew test`.
