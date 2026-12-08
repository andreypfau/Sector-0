# Sector-0: Экосистема БПЛА, операторской экипировки, РЭБ-подавления, гранат и Minecraft-VFX — План разработки

> **For agentic workers:** REQUIRED SUB-SKILL: Use `superpowers:subagent-driven-development` (recommended) or `superpowers:executing-plans` to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Реализовать в Sector-0 полную игровую экосистему из 5 БПЛА (`shahed_136`, `rq20_puma`, `lancet_3`, `fpv_quad_10` Радио/Оптоволокно, `mavic_3t`), 2 пусковых установок (`shahed_launcher_rail`, `lancet_3_catapult`), 4 предметов операторской экипировки (`uav_tablet`, `fpv_controller`, `fpv_goggles`, `mavic_rc`), метаемого магнитного РЭБ (`ew_jammer_dome`), 7 подвесных БЧ/гранат + съёмного АКБ (`uav_battery`, `pg7vl_warhead`, `og7v_warhead`, `fiber_spool_module`, `vog_17_drop`, `hedp_drop_mun`, `m67_frag_grenade`, `f1_frag_grenade`), тактильной 3D-сборки дрона в руках (`UavWorkbenchScreen` + `UavWorkbenchPipRenderer` с вращением/переворотом и перетаскиванием модулей на `ПКМ` с увеличением, инерционным покачиванием и защёлкиванием), аппаратного пульта пусковой в стиле радио (`UavLauncherControlScreen`), физических осколков, волновой акустики и Minecraft-когерентных VFX/шейдеров — без дублирования уже существующих систем.

**Architecture:** Чистая детерминированная физика полёта (`uav_flight.rs`, `quad_flight.rs`), качества радиосигнала (`ew_signal.rs`) и расширений баллистики/осколков живёт в `crates/sector0_ballistics`, а серверная симуляция — в новых dimension-scoped плагинах `uav_plugin.rs` и `grenade_plugin.rs` в `crates/sector0_server`, напрямую переиспользующих уже влитые в `main` (`7048f11`) системы: `blast_physics.rs`, `BlastWaveEvent (0x1B)`, `ew_jammer_plugin.rs` (`EwJammerRegistry::query_uav_jamming`), `equipment_items.rs`, `TacticalIntelState`, `StrategicCameraView (0x20)` и `MapSurfaceAtlas`. На Java-клиенте (Minecraft Fabric 26.4 / Java 25) рендер дронов, модульных подвесов, оптоволокна, экипировки в 1P/3P, живых камер (`CameraMixin`), 3D-планшета (`ArtilleryStrategicCamera`), `GL_NEAREST` pixel-art спрайтов (`DecalTextureAtlas` rows 2–3), запаздывающего Доплера (`VehicleLoopSound`) и анти-чит пост-шейдера помех (`uav_signal.json` с собственным 3-`vec4` UBO `UavSignalData`, без правки существующих `cinema_*.json`) встраивается в уже рабочие точки расширения.

**Tech Stack:** Rust 2024 (Bevy ECS / Steel server, `glam`, `serde`, `sector0_*` workspace), Java 25 (Fabric Loom, Minecraft 26.4, RenderPearl/Blaze3D, GLSL post shaders, Mixins, OpenAL/SoundManager), Bedrock `1.12.0` `.geo.json` (все 19 3D-моделей уже собраны и провалидированы в `assets/{uav,equipment,ordnance}/`), ElevenLabs `.ogg` Vorbis.

**Spec:**
- [2026-12-07-loitering-uav-blast-concussion-acoustics-spec.md](file:///F:/mine_wars/Sector-0/docs/superpowers/specs/2026-12-07-loitering-uav-blast-concussion-acoustics-spec.md)
- [2026-12-07-tactical-uavs-ew-equipment-grenades-spec.md](file:///F:/mine_wars/Sector-0/docs/superpowers/specs/2026-12-07-tactical-uavs-ew-equipment-grenades-spec.md)

## Аудит актуального `main` (`7048f11`): что УЖЕ реализовано и переиспользуется

Чтобы не писать дублирующий код и не сломать существующие тесты, план опирается на следующие уже влитые узлы:
- **Ударная волна, контузия и сверхзвуковой щелчок (ГОТОВО):** `crates/sector0_ballistics/src/blast_physics.rs` (Гопкинсон–Кранц + Садовский + поправка Гёрни–Боуэна для малых зарядов), `BlastWaveEventMsg (0x1B)`, `BlastWaveScheduler.java`, `ConcussionController.java`, `ConcussionAudioMixer.java`, `s0_concussion.fsh`, `concussion.json`, `SupersonicCrackSolver.java`.
- **Купольный РЭБ `ew_jammer_dome` (ГОТОВО, кроме броска по дуге):** `ew_jammer_plugin.rs` (Carried `40 м` / Ground `55 м` / VehicleMounted `65 м` с питанием от генератора, `60 HP`, магнитная привязка к кости танка, `EXT_FLAG_EW_JAMMER_MOUNTED = 1 << 10`), `EwJammerRegistry::query_uav_jamming`, `sector0_radio::jamming::compute_uav_jamming`, `EquipmentWorldRenderer.renderWorldEws`, `EwJammerConfigScreen`, звуки `ew.jammer_hum_loop` / `ew.mag_clamp` / `ew.destroyed_sparks`. **Дорабатываем только:** параболический бросок `ПКМ` (`7.5 м/с`) с магнитным прилипанием на лету + подключение `query_uav_jamming` к БПЛА.
- **Фреймворк экипировки 1P/3P (ГОТОВО):** `equipment_items.rs` (`DataComponents.CUSTOM_DATA` тег `sector0_item_id`), `EquipmentAssetRegistry.java`, `EquipmentWorldRenderer.java`, `AvatarRendererMixin.java` (`Sector0EquipmentLayer`), `GameRendererMixin.java` (`submitFirstPersonHands`), `Sector0Keybinds.shouldBlockVanillaUseItem()`.
- **Живая наклонная 3D-карта и чанк-стриминг (ГОТОВО):** `StrategicViewCenter (0x20)`, `StrategicCameraView` (`radius 6..=22`), `ArtilleryStrategicCamera.java` (живая наклонная 3D-камера Minecraft с Reverse-Z raycast и анти-радарным Fog-of-War), `ArtilleryWorldOverlayRenderer.java`, `MapSurfaceAtlas`.
- **Разведка и лазер (`X` / `V`) (ГОТОВО):** `TacticalIntelState::process_spot_request` (`10 с` трек, `5 с` КД), `record_laser_spot` (`8 с` TTL для «Краснополя»), `TacticalMapSnapshotMsg (0x12)`.
- **Флаг закрытой брони (ГОТОВО):** `SeatDef::is_enclosed: bool` (`crates/sector0_data/src/vehicle.rs:87-88`).
- **Готовые звуки на диске и в `sounds.json`:** `uav.shahed_engine_loop`, `uav.shahed_dive_scream`, `uav.rato_launch`, `uav.shahed_explosion`, `ballistics.shrapnel_whiz`, `ballistics.shrapnel_armor_ping`, `ballistics.supersonic_crack`, `ui.uav_launch_beep`, `ew.jammer_hum_loop`, `ew.mag_clamp`, `ew.destroyed_sparks`.
- **Готовые 3D-ассеты (19/19 провалидированы):** все `.geo.json`, `.png`, `.animation.json` лежат в `assets/uav/`, `assets/equipment/`, `assets/ordnance/` (`assets/uav/` ещё нужно добавить в `client/build.gradle`).

## Global Constraints

- **Протокол `sector0:v1`, `PROTOCOL_VERSION = 2`:** нулевые коллизии опкодов. Все существующие пакеты `0x01..0x0B`, `0x15..0x19`, `0x20` (Client) и `0x01..0x16`, `0x1B`, `0x21..0x25` (Server) остаются байт-в-байт нетронутыми. Новые пакеты занимают строго свободные слоты: Client `0x0C..0x14`, Server `0x17..0x1A`, `0x1C..0x20`, `0x26`.
- **Нулевые коллизии клавиш (`Sector0Keybinds.java`):** 26 существующих `KeyMapping` (`E` enterExit, `F` cabDoors, `;` ewToggle, `LALT` radioPtt, `M`, `N`, `O`, `X`, `V`, `Z`, `K`, `R`, `G`, `H`, ...) не меняются. Новые бинды занимают строго свободные клавиши: **`P`** (`uav_tablet`), **`I`** (`uav_camera_feed`), **`,` / `.`** (`uav_prev` / `uav_next`), **`\`** (`uav_payload_drop`).
- **Строгий инвариант `16 u = 1 блок Minecraft (1.0 м)`:** нос `-Z`, правый борт `+X`, верх `+Y`, рендер через `RenderTypes.entityCutoutCull`, `GL_NEAREST` на всех текстурах и VFX-спрайтах (`DecalTextureAtlas` 32×32 плитки).
- **Анти-чит паритет шейдеров:** пост-шейдер помех `s0_uav_signal.fsh` работает через автономный 3-`vec4` (`48` байт) UBO `UavSignalData` в `post_effect/uav_signal.json` и подключается в `GameRendererMixin` **поверх** `cinema_*`, **поверх** `flir.json` и при **`ShaderTier.OFF`** — выключение шейдеров не убирает помехи РЭБ, а существующие `cinema_*.json` и 57-`vec4` `Sector0ShaderData` остаются нетронутыми.
- **Физическая честность и иммунитет брони:** никаких «магических» телепортаций и неуязвимости оператора; тело оператора остаётся в мире; закрытая броня (`seat.is_enclosed == true`) даёт строгий `0.0` контузии и `0` урона от осколков малых гранат; `1` твёрдый воксельный блок полностью перекрывает осколки `FragmentProjectile`.
- **Обратная совместимость тестов и строгие lint-ограничения:** `VehicleCatalog::load_default().available_ids().len() == 9` (`commands.rs:1162`), в `sector0_server` (вне `#[cfg(test)]`) действует `#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]` — никаких `.unwrap()`/`.expect()`/`panic!()` в production-коде; `cargo test --workspace` и `./gradlew :client:test` должны оставаться зелёными после каждой задачи.

## Review Focus

Пять критичных краевых сценариев, которые спецификации подразумевают, но легко упустить без явных тестов (каждый закреплён тестом в владеющей задаче):
1. **Обрыв или смерть оператора во время пилотирования / «варки» гранаты:** при получении урона, контузии `>= 0.45`, переходе в `Downed`/`Dead`, дисконнекте или посадке в технику сервер обязан принудительно вывести игрока из камеры БПЛА (сброс `UAV_FLAG_OPERATOR_LIVE = 0` в `UavStateBatch (0x19)` + немедленная отправка `FpvLinkTelemetry (0x1E)` с `uav_id = 0` для детерминированного автовыхода в `UavCameraState`) и корректно перевести дрон (Puma — орбита, Mavic — зависание, Lancet с `OpticalLock` — доводка, FPV — баллистическое падение), а передержанная/выроненная при смерти «сваренная» граната должна честно выпасть и взорваться в точке смерти, не зависая навечно (тесты в Task 5 и Task 7).
2. **Охранный `return` в `Sector0WorldRenderer.java:484` и `CameraMixin.java:162`:** если на полигоне нет танков/снарядов, но летает БПЛА или стоит катапульта, `renderWorld` раньше выходил на строке 484 — дроны, пусковые, оптоволокно и очаги огня должны рендериться ДО этой проверки; аналогично `CameraMixin` при `seat == null` не должен гасить `ArtilleryStrategicCamera` при открытом `uav_tablet` и обязан перехватывать камеру для `UavCameraState` (тесты в Task 8 и Task 10).
3. **Удар `Lancet-3` с `OpticalLock` в дым vs под РЭБ:** активный `ew_jammer_dome` глушит видеопоток оператора (`link_q -> 0`), но НЕ сбивает уже захваченный `OpticalTerminalLock`, тогда как пересечение луча ГСН с `ActiveSmokeCloud` (`G`/`H`) обязано немедленно сорвать захват `OpticalLock` (тест в Task 6).
4. **Оптоволоконная нить vs бесконечный полёт / взрыв / гусеницы / угол здания:** оптоволокно игнорирует `ew_jammer_dome` и стены (`link_q == 1.0`), но обязано рваться строго при `L_used >= 1800 м`, при пересечении сегмента взрывом (`blast_power >= 2.0`), при наезде гусениц техники на лежащий на земле сегмент и при резком перегибе `>= 165°` вокруг вокселя на скорости `> 14 м/с` после `0.6 с` предупреждения (тесты в Task 3 и Task 7).
5. **Блокировка ванильного ввода Minecraft при пилотировании пешком:** когда пехотинец на ногах сидит в очках FPV / пульте Mavic / камере Lancet, `WASD`, `Space`, `Shift`, колесо мыши, ЛКМ/ПКМ и хотбар не должны двигать тело игрока, ломать блоки, бить руками или переключать предмет в руках — тело стоит на месте и уязвимо, а `Esc`/`I` мгновенно возвращает контроль (тест в Task 10).

---

# ЧАСТЬ A. Полный перевод каждого дрона, экипировки, боеприпаса и эффекта в формат Minecraft (Sector-0)

Эта часть фиксирует каждую визуальную, физическую, звуковую и UX-деталь в точных терминах движка Sector-0 (`16 u = 1 блок`, `GeoModel` + `RenderTypes.entityCutoutCull`, `DataComponents.CUSTOM_DATA`, `DecalTextureAtlas` 32×32 `GL_NEAREST`, `MuzzleBlastPool`, `Sector0ShaderBridge`, `ArtilleryStrategicCamera`, `VehicleLoopSound`).

## A.1. Детальная матрица всех 5 БПЛА и 2 пусковых установок в Minecraft

### 1. `shahed_136` + `shahed_launcher_rail` (Тяжёлый автономный камикадзе `45 кг`)
- **Масштаб в блоках Minecraft:** планер `3.59 × 2.48 × 0.91` блока (`57.45 × 39.72 × 14.5 u`), пусковая рельса `4.12 × 2.05 × 1.96` блока (`+18°` тангаж, опоры строго на `y = 0.0` блока).
- **Покостная анимация в `UavWorldRenderer.java` (процедурно поверх `GeoModel`):**
  - `propeller` (`pivot [0, 0, 26.2]`): непрерывное вращение по локальной оси `Z` (`4200 RPM` крейсер → `4800 RPM` пикирование); при `RPM > 1500` добавляется полупрозрачный 1-пиксельный октагональный диск размытия лопастей (`alpha = 0.22`, `TRANSLUCENT_CULL_NO_DEPTH_WRITE`).
  - `elevon_left` / `elevon_right` (`pivot [±9.0, 0, 18.2]`): отклонение по локальной оси `X` (`±22°`) напрямую из полей `elevon_left_rad` / `elevon_right_rad` пакета `UavStateBatch (0x19)`.
  - `rato_booster` (`pivot [0, -4.4, 15.0]`): рендерится только при `(flags & UAV_FLAG_RATO_ATTACHED) != 0` (первые `0.45 с`). В момент снятия бита клиент спавнит клиентский падающий 3D-объект `RatoJettisonDebris` (использует геометрию кости `rato_booster` с гравитацией `9.81`, вращением `220 °/с` и дымным хвостом `4.0 с`).
  - `wing_left` / `wing_right`: при `UAV_FLAG_WING_LEFT_DESTROYED` / `WING_RIGHT_DESTROYED` соответствующая консоль + `wingtip_*` + `elevon_*` скрываются на скелете, а в точке отрыва спавнятся `4` горящих пиксельных обломка и непрерывный шлейф чёрного дыма + оранжевого огня (`VOXEL_FLAME`) во время `BurningSpiral`.
  - `engine` (`pivot [0, 0, 21.5]`): при активном `FLIR` (`flir.json`) кость рендерится через `ThermalGlowColor.fromHeat(0.95f)` — яркая белая точка, видимая с `900–1100` блоков!
  - `shahed_launcher_rail`: кость `rail_assembly` (`Bedrock [-18, 0, 0]`) держит `drone_mount` (`local pivot [0, 16.8, -3.5]`). При `state == Armed` клиент рендерит `shahed_136` в матрице `drone_mount` (бугели `y = -4.2 u` ложатся заподлицо на рельсу). При `state == Firing` (`0..0.275 с`) `drone_mount` скользит вперёд по `-Z` на `s(t) = 0.5 · 84.4 · t²` (`0 → 3.2` блока). На `control_box` рисуется эмиссивный диод (`0xFF38E860` ARMED / `0xFFE84038` EMPTY / мигающий `0xFFF0B838` RELOADING).
- **Взаимодействие с блоками и миром Minecraft:**
  - Ставится на ровные твёрдые блоки (проверка `<= 12°` по `4` углам рамы, чистый коридор `12` блоков вперёд и `8` назад).
  - RATO-пуск запускает `BackblastEvent (0x14)` позади `blast_shield` (`10` блоков, `±26°`, ломает хрупкие блоки/стёкла/заборы, `85 HP` пехоте) + `addPointLight(range = 34 м, intensity = 3.2, RGB(1.0, 0.62, 0.18))` + `RATO_PLUME` спрайты.
  - Взрыв БЧ `45 кг` вызывает `ExplosionRequest` (`blast_power = 14.5`, `max_crater_depth = 5` блоков, радиус пролома `~13` блоков) + `4–7` серверных очагов `FuelFirePatch` (`12 с`, `14 DPS` пехоте, поджигают воздух над воронкой кубическими языками `VOXEL_FLAME` + тёплой подсветкой `addPointLight(12 м)` + `FLIR 0.90`) + `80` (`96` при воздушном подрыве) физических `FragmentProjectile` (`950–1350 м/с`, `r = 0.075 м`, `14–18 мм` RHA) + `BlastWaveEvent (0x1B)` (`tnt_eq_kg = 45.0`, контузия пехоты до `148` блоков, `0.0` внутри закрытых танков!).
  - Взаимодействие с **танками**: прямое попадание в крышу (`<= 65 мм` RHA, радиус поиска тонкой плиты `2.4 м`) даёт `overpressure_kill`; близкий разрыв `3–12` блоков через новый `resolve_vehicle_blast_splash` рвёт гусеницы/шины/оптику/ДЗ/RCWS, не убивая закрытый экипаж.
- **Управление в Minecraft:** `E` у рельсы (`<= 3.5` блока) или клавиша `P` с `uav_tablet` открывает `UavMissionScreen` (на базе живой наклонной 3D-камеры `ArtilleryStrategicCamera`, без 2D-карты!): ЛКМ ставит/тащит до `8` поворотных точек `WP1..WP8 → TGT` с 3D-лентами маршрута над блоками, `Q/E` меняет высоту `40–160` блоков AGL, `Tab` переключает `DIRECT DIVE ↔ LOITER ORBIT (R = 120 блоков)`, `Space` — пуск / `DIVE NOW`.
- **Звук (уже есть `.ogg` в `sounds.json`):** `uav.shahed_engine_loop` (`RetardedLoopSound`, слышим `600–1150` блоков с задержкой `R/343` и Доплером `0.85–1.20×`), кроссфейд в `uav.shahed_dive_scream` (`1.55×` в пикировании), `uav.rato_launch`, `uav.shahed_explosion` (`1400` блоков), `ui.uav_launch_beep`.

### 2. `rq20_puma` (Высотный ISR-разведчик НАТО с гимбалом `1×–16×` + `FLIR` + `LRF`)
- **Масштаб в блоках Minecraft:** размах `2.89` блока (`46.2 u`), длина `1.69` блока (`27.0 u`).
- **Покостная анимация:**
  - `propeller` (`pivot [0, 0.1, -11.6]`): вращение вокруг `Z` (`2800 RPM`) + тонкий полупрозрачный диск размытия.
  - `gimbal_yaw` (`pivot [0, -1.45, -5.0]`, ось `Y` `360°`) → `gimbal_pitch` (`pivot [0, -2.35, -5.0]`, ось `X` `-90°..+10°`): гиростабилизированное наведение на мировую точку взгляда оператора (вычитаем крен и тангаж планера!).
  - `wing_left` / `wing_right`: при уничтожении ПВО (`18 HP`) консоль скрывается, планер валится в штопор без взрыва (`BurningSpiral` + тонкий серый дым АКБ). При уничтожении `gimbal` (`14 HP`) экран камеры оператора показывает `CAM DESTROYED` (чёрный шум), `X`/`V` блокируются.
  - `FLIR`: низкий нагрев `fuselage` (`thermal01 = 0.22`) — слабая серо-белая точка в небе (обнаружение с `380–450` блоков).
- **Взаимодействие с Minecraft:**
  - **Ручной бросок с руки:** держа предмет `rq20_puma` в руке на ногах (`is_enclosed == false`), нажатие `ПКМ` проигрывает замах `0.65 с`, удаляет предмет из слота и спавнит дрон в `HandLaunchClimb (10)` под `+22°` (`11 → 18.5 м/с`, набор `165` блоков AGL).
  - **Автопилот + живая камера:** через `uav_tablet` (`P`, `MapMode.RECON_ORBIT`) задаётся маршрут `WP1..WP8` или круговая 3D-орбита `R ∈ [140, 220]` блоков прямо над миром Minecraft (`ArtilleryStrategicCamera`). Нажатие `I` переносит `CameraMixin` в мировую позицию `gimbal_pitch` (с автоматическим чанк-стримингом `StrategicViewCenter (0x20)` вокруг точки взгляда/дрона!).
  - **Разведка и лазер:** `Z`/колесо `1×/4×/8×/16×` (делитель FOV в `CameraMixin`), `K` включает `FLIR` (`flir.json` + `uav_signal.json` поверх!), `Space` включает `Ground Lock` (автоудержание блока/точки под планером), `X`/СКМ шлёт `SpotTargetRequest` из `gimbal_pitch` до `1100` блоков (`10 с` живой маркер врага на карте команды!), `V` ставит `LaserSpotBlip` (`8 с` — «Краснополь» Мсты-С наводится по лучу с неба!).
  - **Возврат:** запас батареи `240 с`; `R` включает `RTH` (снижение к точке запуска; подбор `E` возвращает предмет `rq20_puma` в инвентарь).
- **Звук:** новый `uav.puma_motor_loop` (`attenuation_distance = 360`, тихий электромотор, слышим на земле с `180–350` блоков через `RetardedLoopSound`).

### 3. `lancet_3` + `lancet_3_catapult` (Х-крылый антитанковый снайпер `KZ-6` `300 мм RHA` + оптический захват)
- **Масштаб в блоках Minecraft:** БПЛА `1.76 × 1.32 × 0.52` блока (`28.1 × 21.1 × 8.3 u`), катапульта `2.19 × 1.07 × 1.02` блока (`+22°`, опоры на `y = 0.0`).
- **Покостная анимация:**
  - `lancet_3`: `propeller` (`pivot [0, 0, 13.0]`, ось `Z`, `3600 RPM` → `5200 RPM` в пикировании), `elevon_left` / `elevon_right` (`pivot [±3.6, 0, 9.6]`, ось `X`, `±20°`), `camera_nose` (`pivot [0, 0, -12.6]` — точка камеры 1P оператора!). `FLIR`: `fuselage` `0.28`.
  - `lancet_3_catapult`: `rail_assembly` (`Bedrock [-22, 0, 0]`), `drone_mount` (`local pivot [0, 11.75, -1.5]`) — при `Firing` каретка проскальзывает вперёд `-Z` на `1.85` блока за `0.22 с` (`0 → 24 м/с`), **без факела и без `backblast`** (бесшумный жгутовый старт!).
- **Двухэтапный геймплей и анти-РЭБ `Optical Lock`:**
  - Пехотинец ставит катапульту `ПКМ` на блок (уклон `<= 15°`, `6` блоков спереди свободно, установка `3.0 с`; `Shift+E` — сложить или перезарядить за `6.0 с`).
  - **Этап 1:** через `uav_tablet` (`P` / `E` на катапульте) задаются `WP1..WP4` на высоте `80–160` блоков; дрон идёт `30.5 м/с` (`110 км/ч`) и встаёт в круг `R = 95` блоков над целью.
  - **Этап 2:** нажатие `I` переносит камеру в `camera_nose` (`1×/2×/4×`, только дневная оптика `Normal` — баланс!). Мышь управляет пикированием (`5.5 g`), `W/S` — тяга; в пикировании `-35°..-70°` разгоняется до **`83 м/с` (`300 км/ч`)** с нарастающим свистом `uav.lancet_dive_whine`!
  - **Оптический захват (`ЛКМ` / `Space`):** сервер проверяет конус `3.0°` на `<= 420` блоков на пересечение с OBB вражеской техники (блокируется твёрдыми блоками и `ActiveSmokeCloud`!). При успехе включается `OpticalTerminalLock (8)` + `UAV_FLAG_OPTICAL_LOCK`: в `UavHudOverlay` горит зелёная рамка `[LOCKED]`, а бортовая 3D PN (`N = 4.0`, `45 м/с²`) **доводит дрон прямо в танк даже при `link_q == 0.0` под включённым `ew_jammer_dome`**! Срыв захвата происходит только если цель поставила дым (`G`/`H`) или ушла за дом!
- **Эффект БЧ `KZ-6` (`3.0 кг` / `300 мм` RHA):**
  - Синтетический `ShellKind::Heat` строго вдоль вектора скорости → пробивает крыши ОБТ (`30–65 мм`), МТО, борта (`80–140 мм` без ДЗ) и любые САУ/РСЗО, рождая `28` внутренних осколков `spall_rays` (пожар/БК); гасится на `ERA` и толстом лбе башни (`600+ мм`).
  - Взрыв: `blast_power = 5.5` (воронка `1–2` блока), `24` лёгких осколка, `BlastWaveEvent` (`W_blast = 2.4 кг`, контузия до `~55` блоков).
- **Звук:** новые `uav.catapult_launch` (`96` блоков, упругий щелчок жгута), `uav.lancet_dive_whine` (`520` блоков, `RetardedLoopSound` с резким Доплером).

### 4. `fpv_quad_10` (Боевой 10" FPV-камикадзе: Радио ИЛИ Оптоволокно + сменные БЧ `PG-7VL` / `OG-7V`)
- **Масштаб в блоках Minecraft:** `1.02 × 0.73 × 0.36` блока (`16.3 × 11.6 × 5.8 u`).
- **Покостная анимация и модульные дочерние рендеры:**
  - `rotor_fl`, `rotor_fr`, `rotor_rl`, `rotor_rr`: вращение по `Y` (`FL/RR` CW, `FR/RL` CCW, скорость пропорциональна газу `u_thr` `1800–6500 RPM`) + лёгкие полупрозрачные круги размытия.
  - `fpv_cam` (`pivot [0, 1.85, -3.1]`): наклон по `X` (`+15°..+45°` вверх от ползунка/мыши) — задаёт точку и базовый тангаж камеры `CameraMixin`!
  - `vtx_antenna`: **скрывается** при `(flags & UAV_FLAG_FIBER_OPTIC) != 0`!
  - **`payload_mount` (`pivot [0, -0.45, -1.2]`):** если `(flags & UAV_FLAG_PAYLOAD_ATTACHED) != 0`, клиент рендерит прямо в матрице этой кости 3D-модель `pg7vl_warhead` (`scale = 1.0`) или `og7v_warhead` (`scale = 1.0`) из `OrdnanceAssetRegistry` — в мире и в прицелах танка визуально видно, какая именно БЧ висит под дроном!
  - **`spool_mount` (`pivot [0, -0.45, 3.6]`):** при `UAV_FLAG_FIBER_OPTIC` рендерится 3D-модель `fiber_spool_module` (`scale = 1.0`), а от её заднего сопла (`z_local = +3.9 u`) тянется еле заметная нить `FiberFilamentRenderer`!
  - `FLIR`: `battery` + 4 мотора имеют `thermal01 = 0.35` (обнаруживается с `350–450` блоков).
- **Физика 6-DoF в Minecraft (`quad_flight.rs`):**
  - Радио: `T_max/m = 34.0 м/с²`, `v_max = 34.0 м/с` (`122 км/ч`), батарея `120 с`, `R_ctrl = 1600 м`, высокая уязвимость к РЭБ (`susceptibility = 1.00`).
  - Оптоволокно (`+0.85 кг`): `T_max/m = 27.9 м/с²`, `v_max = 26.0 м/с` (`93.6 км/ч`), батарея `105 с`, **`susceptibility = 0.00` (`link_q === 1.00` в упор к РЭБ и в бетонных подвалах!)**, но строгий лимит нити `1800` блоков и риск обрыва (перегиб `>= 165°` вокруг угла блока на `> 14 м/с` после `0.6 с` предупреждения, взрыв `blast_power >= 2.0` или гусеница танка по узлу нити!).
  - 2 режима (`Tab`): **`STABILIZED`** (`W/S` вперёд/назад, `A/D` стрейф, `Space/Shift` высота с автозависанием, мышь `X` рыскание, мышь `Y` наклон камеры) и **`ACRO`** (`W/S` прямой газ, `A/D` yaw `±360 °/с`, мышь `X/Y` roll/pitch `±540 °/с` с полным 3-осевым креном в `CameraMixin.sector0$applyRotationWithRoll` и широким `FOV = 105°`!).
- **Контактные «усы» и 2 БЧ:**
  - Взведение (`UAV_FLAG_WARHEAD_ARMED`) после `>= 15.0` блоков от старта и `>= 0.08 с`. Удар при `v >= 4.0 м/с` (или ручной подрыв `ЛКМ`) детонирует БЧ вдоль вектора скорости:
    - **`pg7vl_warhead`:** `Heat`, **`500 мм` RHA** (`260 мм` @ `60°`), `blast_power = 3.2` (пролом `1` блока), `16` осколков, `W_blast = 0.55 кг` (контузия `~28` блоков). Прожигает крыши/МТО/погон/борта ОБТ, гасится на `ERA` и лбе башни.
    - **`og7v_warhead`:** `He`, `12 мм` RHA (`0` пробития по ОБТ — искры + `shrapnel_armor_ping`), `blast_power = 2.8`, **`60` физических `FragmentProjectile`** (`950–1280 м/с`, `r = 0.060 м`, `7–10 мм` RHA) — зачищает комнаты и окопы до `18` блоков!
- **Требование к экипировке:** для полёта нужны **`fpv_controller` в руках + `fpv_goggles` в инвентаре/на голове** (при входе в камеру `fpv_goggles` автоматически опускаются на глаза модели игрока в 3-м лице!).
- **Звук:** новый `uav.fpv_scream_loop` (`260` блоков, слышим `120–220` блоков, экстремальный Доплер + pitch от газа `0.80× → 1.45×`!).

### 5. `mavic_3t` (Многоразовый разведчик-бомбардировщик `1×–28×` + `FLIR` + сбросы с воздушным подрывом)
- **Масштаб в блоках Minecraft:** `1.00 × 0.59 × 0.21` блока (`16.0 × 9.5 × 3.3 u`).
- **Покостная анимация и подвес:**
  - `arm_fl/fr/rl/rr`: разложены в полёте (`0°`), складываются при переноске/посадке (`±125° / ±135°` как в `mavic_3t.animation.json`).
  - `rotor_fl/fr/rl/rr`: быстрое тихое вращение CW/CCW.
  - `gimbal_pitch` (`pivot [0, 1.25, -3.1]`): наклон `0°..-90°` (`Tab` мгновенно перещёлкивает `Горизонт ↔ Надир -90°`).
  - **`drop_mount` (`pivot [0, 0.05, 0.2]`):** рендерит прикреплённую 3D-модель загруженного сброса (`vog_17_drop`, `hedp_drop_mun`, `m67_frag_grenade` или `f1_frag_grenade` с `scale = 0.30`). После сброса модель на `drop_mount` скрывается (для `vog_17_drop` остаётся `1` шт. до второго сброса!).
  - `FLIR`: `body` `0.30` (маленькая тёплая точка, заметна в `320–400` блоков).
- **4 типа сбросов и «стаканчик» воздушного подрыва:**
  - `vog_17_drop` (**`2` сброса!**): мгновенный ударный взрыватель, `blast_power = 1.9` (стекло/доски, `0` воронка), **`40` осколков** (`8 м` летальность).
  - `hedp_drop_mun` (`1` сброс): ударный мини-КС, вертикальная стабилизация носом `-90°` вниз, **`58 мм` RHA** (пробивает `30–45 мм` крышу МТО танка → `-45..65% HP` двигателя + `45%` пожар МТО, пробивает крышу САУ/РСЗО!) + `24` осколка + пролом `1` блока крыши.
  - `m67_frag_grenade` / `f1_frag_grenade` (`1` сброс в «стаканчике»): при сбросе `ЛКМ` / `\` скоба `safety_spoon` мгновенно отстреливается в воздухе и тикает запал (**`F-1: 3.80 с`**, **`M67: 4.20 с`**). С высоты **`65–78` блоков AGL** (зелёный коридор `AIRBURST OPT` на HUD!) граната подрывается **в воздухе на `2–4` блоках над окопом** — сферический осколочный дождь `55`/`72` `FragmentProjectile` без шанса убежать!
- **Многоразовость и управление (`mavic_rc` БЕЗ `ArtilleryMapScreen`):**
  - `ПКМ` с `mavic_rc` запускает/подключает `mavic_3t` (`ManualHoverRecon = 7`, `0..18 м/с`, автозависание при отпускании `WASD`, `180 с` АКБ).
  - `Z`/колесо `1×/4×/12×/28×`, `K` `Normal ↔ FLIR`, `X`/СКМ — развед-отметка на общую карту команды, `R` — `RTH`. Посадка и `E` забирает дрон (перезарядка АКБ и сбросов `3.0 с`; `Shift+E` меняет тип сброса).
- **Звук:** новые `uav.mavic_buzz_loop` (`180` блоков, слышим `80–160` блоков) и `uav.drop_servo_click` (`24` блока + UI-щелчок).

---

## A.2. Перевод экипировки, гранат и метаемого РЭБ в предметы и рендер Minecraft

Все предметы регистрируются в `equipment_items.rs` с тегом `DataComponents.CUSTOM_DATA -> { "sector0_item_id": "<id>" }` (прокси-предметы ванильного Minecraft подменяются на 3D `GeoModel` в `EquipmentWorldRenderer` 1P и `AvatarRendererMixin` 3P — никаких кастомных Fabric `Item` регистраций, 100% сетевая совместимость со Steel-сервером!):

| `sector0_item_id` | Ванильный прокси (`Kind`) | Стак | Слот / Рендер 1-го лица (`EquipmentWorldRenderer`) | Рендер 3-го лица (`AvatarRendererMixin`) | Действия игрока |
|---|---|---|---|---|---|
| `uav_tablet` | `minecraft:filled_map` | `1` | Двуручный планшет перед грудью, наклонён к камере; эмиссивный экран `screen` мягко светится зелёной картой | Две руки держат планшет перед торсом (`CROSSBOW_HOLD`), ночью видно мягкое свечение экрана | `ПКМ` или `P` — открыть `UavMissionScreen` (3D-карта) |
| `fpv_controller` | `minecraft:compass` | `1` | Двуручный пульт снизу экрана; **`stick_left` и `stick_right` реально шевелятся** от `WASD`/мыши! Эмиссивный OLED `screen` | Две руки на уровне пояса с пультом (`CROSSBOW_HOLD`) | `ПКМ` или `I` (при наличии `fpv_goggles`) — запуск/вход в `fpv_quad_10` |
| `fpv_goggles` | `minecraft:leather_helmet` (или слот инвентаря) | `1` | В руке — показ очков с линзами; при входе в FPV-камеру руки не рисуются (вид из `fpv_cam`) | Привязка к **`model.head`**! Вне полёта — подняты на лоб/каску (`pitch -32°`); **во время полёта — опущены прямо на глаза** (`0°`, антенны `ant_patch`/`ant_omni` торчат спереди!) | Носятся в шлеме или инвентаре (автонадевание при старте FPV) |
| `mavic_rc` | `minecraft:clock` | `1` | Двуручный пульт с ярким эмиссивным FLIR-экраном `screen` и живыми стиками `stick_left/right` | Две руки держат пульт перед грудью (`CROSSBOW_HOLD`) | `ПКМ` или `I` — запуск/вход в `mavic_3t` |
| `ew_jammer_dome` *(уже есть)* | `minecraft:heavy_weighted_pressure_plate` | `1` | Уже работает (`submitFirstPersonHands`) | Уже работает (`CROSSBOW_HOLD`) | `ЛКМ` / `;` — вкл/выкл в руках; **`ПКМ` — параболический бросок `7.5 м/с`** (магнитом на танк или на блок!); `E` — подобрать |
| `m67_frag_grenade` / `f1_frag_grenade` | `minecraft:snowball` / `minecraft:egg` | `4` | В правой руке 3D-граната с костной анимацией: удержание `ЛКМ` → левая рука подплывает и вытягивает `pin_ring` (`0.42 с` + `grenade.pin_pull`); `ПКМ` → `safety_spoon` скрывается и спавнится вращающаяся 3D-частица скобы (`grenade.spoon_pop`)! | В правой руке (`ITEM` / замах `BOW_AND_ARROW` при удержании `ЛКМ`); при `PinPulled`/`SpoonPopped` (через `GrenadeEvent`) скрываются `pin_ring` / `safety_spoon` | Удержание `ЛКМ` (чека) → опц. `ПКМ` («варка» `4.2/3.8 с`) → отпуск `ЛКМ` (`19.5 м/с` вверх / `Shift` `9.2 м/с` подкат); `R` до варки — вернуть чеку |
| `rq20_puma`, `fpv_quad_10`, `mavic_3t`, `shahed_launcher_rail`, `lancet_3_catapult` | `minecraft:phantom_membrane`, `minecraft:iron_trapdoor`, `minecraft:copper_ingot`, `minecraft:rail`, `minecraft:activator_rail` | `1` | Предпросмотр 3D-модели в руках (`scale 0.25–0.45`) + зелёный голографический силуэт установки на блоках (для рельсы/катапульты по образцу EW-силуэта!) | Двуручная переноска (`CROSSBOW_HOLD`) | `ПКМ` — ручной бросок `Puma`, запуск `FPV`/`Mavic` с площадки или развёртывание пусковой/катапульты |
| `pg7vl_warhead`, `og7v_warhead`, `fiber_spool_module`, `vog_17_drop`, `hedp_drop_mun`, `uav_battery` | `minecraft:firework_rocket`, `minecraft:blaze_rod`, `minecraft:string`, `minecraft:fire_charge`, `minecraft:ghast_tear`, `minecraft:copper_block` | `4` | 3D-модель модуля в руке | В руке (`ITEM`) | Автоматически появляются в боковой полупрозрачной панели 3D-сборки дрона (`UavWorkbenchScreen`), вытягиваются на `ПКМ` с увеличением и качанием и защёлкиваются на слоты дрона |

### Тактильная 3D-сборка дрона (`UavWorkbenchScreen` + `UavWorkbenchPipRenderer`) и пульт пусковой (`UavLauncherControlScreen`)
- **3D-сборка дрона в руках (по архитектуре `TacticalRadioScreen` + `TacticalRadioPipRenderer`):**
  - Взяв `fpv_quad_10`, `mavic_3t` или `rq20_puma` в руку и нажав `Shift+ПКМ` (или `ПКМ` на неподготовленном дроне без АКБ), игрок плавно поднимает 3D-модель дрона на центр экрана (`0.34 с` `easeOutCubic`, `0.26 с` закрытие, фон затемняется `0 → 0.56`, лёгкий параллакс курсора и 3-точечный студийный свет RenderPearl PiP).
  - **Свободное вращение 360° + переворот:** перетаскивание `ЛКМ` крутит дрон по `yaw` без ограничений и по `pitch` `-180°..+180°` (можно буквально **перевернуть дрон вверх дном**, чтобы подлезть к нижним креплениям `payload_mount` / `spool_mount` / `drop_mount`, а сверху — к отсеку `battery`!), колесо мыши приближает (`0.68..1.60`), кнопка `[FLIP]` / двойной клик мягко переворачивает/сбрасывает вид.
  - **Боковая полупрозрачная панель в единой военной гамме (`PanelTheme.EW_OLIVE_ARMOR`):** справа вертикальный полупрозрачный стеклянный лоток (`0xB8141A17`, тонкая оливковая рамка `0xAA4E5D52`, без визуального шума) с миниатюрными 3D-карточками всех совместимых предметов из инвентаря игрока (`uav_battery`, `pg7vl_warhead`, `og7v_warhead`, `fiber_spool_module`, `vog_17_drop`, `hedp_drop_mun`, `m67_frag_grenade`, `f1_frag_grenade`).
  - **Вытягивание на `ПКМ` с масштабированием, физическим покачиванием и защёлкиванием:**
    - Зажатие **`ПКМ`** на карточке в боковой панели вытягивает 3D-модуль наружу: масштаб плавно растёт от миниатюры лотка (`0.32`) до реального 1:1 размера дрона (`1.00`) за `0.24 с` с упругим доводчиком (`easeOutBack`), а двухосевой затухающий маятник (`pendulumPitch/Roll`, физика пружины как у `antennaSpringDeg` в рации!) даёт живое инерционное **покачивание предмета** от импульса вытягивания и движения мыши.
    - При ведении предмета над совместимым слотом дрона (видимым со стороны камеры: сверху `battery`, снизу на перевёрнутом дроне `payload_mount` / `spool_mount` / `drop_mount`) подсвечивается мягкий контур посадочного места (`HOVER_RIM_ARGB`) и включается магнитное доведение ориентации; отпускание `ПКМ` (или наведение в центр слота) проигрывает **анимацию плотного надевания (`0.20 с` slide-in + микро-отдача корпуса дрона + щелчок `ew.mag_clamp` / `radio.toggle_clunk`)**! Снятые обратно модули так же вытягиваются `ПКМ` с дрона в панель.
    - Сервер синхронизирует и валидирует сборку через `UavEquipmentAction (0x10)` (`ConfigureDroneLoadout`) — честно списывает/возвращает предметы в инвентарь и сохраняет сборку для запуска!
- **Аппаратная панель пусковой установки (`UavLauncherControlScreen` — в стиле `EwJammerConfigScreen` / `VehicleRadioScreen`):**
  - При взаимодействии `E` с `shahed_launcher_rail` или `lancet_3_catapult` снизу плавно выезжает аппаратный пульт (`Pseudo3DUiToolkit.computeBottomRiseTransform`, `PanelTheme.EW_OLIVE_ARMOR`): ручки азимута рельсы (`±15°`) и высоты (`40–160 м`) `Pseudo3DKnob`, 7-сегментные индикаторы (`AZM`, `ALT`, `AMMO`, `WP`, `STATE`), кнопки с подсветкой `3D МАРШРУТ` (бесшовный переход в `UavMissionScreen` и обратно), `DIRECT ↔ LOITER`, `RELOAD`, и **2-фазный тумблер `LAUNCH` под красной защитной крышкой** (`Pseudo3DGuardedToggle`)!
- **Ощущение пилотирования (микро-отдача и живой отклик):**
  - В `UavCameraState` + `CameraShakeController`: реалистичная высокочастотная вибрация винтов/перегрузки `G` на `FPV`, резкий воздушный бафтинг в пикировании `-60°` на `Lancet-3`, мягкая гимбальная инерция на `Mavic 3T`/`Puma`, синхронизированная с нарастающим радиошумом `ew.radio_static_loop`, щелчками `radio.knob_tick`/`uav.drop_servo_click` и пост-шейдером `s0_uav_signal.fsh`.

---

## A.3. Перевод ВСЕХ эффектов (VFX, шейдеры, свет, оптоволокно, акустика) в формат Minecraft

### 1. 8 новых `32×32` `GL_NEAREST` pixel-art спрайтов в `DecalTextureAtlas.java` (свободные строки 2–3!)
`vfx_sprite_atlas` (`128×128`, `4×4` сетка, строгий `FilterMode.NEAREST`, 0 размытия, ступенчатая пиксельная кромка в 2–4 пикселя, 4-цветная военная палитра):
- `(0, 2) PIXEL_FLASH`: многоугольная бело-жёлтая пиксельная вспышка (`#FFFFFF → #FFF098 → #FF8A1C`, жёсткий порог альфы, идеальный пик в `s0_bloom_extract.fsh`).
- `(1, 2) AIRBURST_STAR`: звёздчатый серый/белый «ёжик» воздушного подрыва гранаты `M67`/`F-1` (чётко отличается от наземного выброса земли!).
- `(2, 2) SHAPED_JET`: острая узкая бело-голубая плазменная игла кумулятивной струи (`PG-7VL` / `KZ-6` / `HEDP`).
- `(3, 2) FRAG_SPARK`: хлёсткий пиксельный штрих раскалённого осколка/рикошета от брони (`#FFF6C8 → #FF7A14`).
- `(0, 3) VOXEL_FLAME`: ступенчатые языки пламени для `FuelFirePatch` (остаточный авиабензин Shahed-136) и горящих обломков (`#FFF2A6 → #FF6E18 → #A82208`).
- `(1, 3) PROP_DUST`: лёгкий песочно-серый пиксельный вихрь пыли/снега под винтами `FPV` / `Mavic` при зависании `< 2.5` блоков над землёй!
- `(2, 3) EW_PULSE`: тонкое угловатое пиксельное кольцо радиопомех/искр короткого замыкания при уничтожении `ew_jammer_dome`.
- `(3, 3) RATO_PLUME`: плотный ярко-оранжевый с белым ядром пиксельный факел ускорителя RATO `shahed_136`.

### 2. Таблица точных рецептов эффектов в `MuzzleBlastPool` + `Sector0ShaderBridge.addPointLight`
| Событие | Спрайты и частицы (`MuzzleBlastPool`) | Динамический свет (`addPointLight`) | Воксели / Блоки / FLIR |
|---|---|---|---|
| **Взрыв гранаты `VOG-17` / `F-1` / `M67`** | `1` `PIXEL_FLASH` (`1.6–2.6 м`, `0.10 с`), `5–6` `SMOKE` (`0.6 → 2.4 м`, `3.2 с`), `14–22` `FRAG_SPARK`, `8–12` `DirtClod` (цвета блока!), `ShockwaveRing` (`0.4 → 3.2 м`, `0.22 с`). При **Airburst** (в воздухе): `AIRBURST_STAR` + сферический веер искр и `0` комьев земли! | `range = 18 м`, `int = 1.20`, `0.25 с`, `RGB(1.0, 0.72, 0.34)` | `blast_power 1.9–2.6` (стекло/доски/мягкий грунт `0–1` блок); `FLIR 0.90` остывает `6 с`. |
| **Сброс `HEDP`** | `SHAPED_JET` (`1.2 м`, `0.14 с`) по нормали входа, `4` чёрных `SMOKE` (`2.5 с`), `18` `FRAG_SPARK`. | `range = 16 м`, `int = 1.55`, `0.20 с`, `RGB(1.0, 0.88, 0.62)` | Пролом `1` блока крыши / пробитие МТО танка + `45%` пожар. |
| **Удар `PG-7VL` / `Lancet KZ-6` (HEAT)** | `1` `PIXEL_FLASH` (`2.8–4.2 м`, `0.16 с`) + `SHAPED_JET`, `32–42` направленных `FRAG_SPARK` по нормали, `8–10` плотных чёрных `SMOKE` (`1.5 → 5.5 м`, `7.0 с`), `18` `DirtClod`. | `range = 26 / 34 м`, `int = 2.60 / 3.40`, `0.38 с`, `RGB(1.0, 0.78, 0.36)` | `blast_power 3.2 / 5.5` (`1–2` блока); пик в `s0_bloom_extract.fsh`. |
| **Удар `OG-7V` (FPV ОФ)** | `PIXEL_FLASH` (`3.2 м`), `10` тёмно-серых `SMOKE` (`5.5 с`), `36` быстрых `FRAG_SPARK`, `ShockwaveRing` (`6.5 м`). | `range = 24 м`, `int = 2.10`, `0.30 с`, `RGB(1.0, 0.62, 0.22)` | `blast_power 2.8`, `60` физических осколков. |
| **Удар `Shahed-136` (`45 кг`)** | **Стадия 1 (`0–0.3 с`):** `PIXEL_FLASH` (`5.5 → 13 м`, `0.22 с`) + `SHOCK_DOME` (`4 → 22 м`) + наземный `ShockwaveRing` (`2 → 32 м`, `0.65 с`). **Стадия 2 (`0.15–22 с`):** `18` `VOXEL_FLAME` (`2.5 → 9.5 м`, `2.6 с`), 30-блоковый гриб (`14` ножка + `18` шапка `SMOKE`, `18–22 с`), `56` `DirtClod`, `48` `FRAG_SPARK`, `4–7` очагов `FuelFirePatch` (`12 с` догорания на блоках!). При `AirburstWarheadHit`: сферическое облако `R = 14 м` + дождь горящих обломков. | **`range = 75 м`, `int = 6.50`, `0.95 с`**, `RGB(1.0, 0.46, 0.10)` + мерцающие `12 м` огни от `FuelFirePatch` | `blast_power 14.5`, воронка до `5` блоков глубины; `FLIR 0.90` `18 с`. |
| **Оптоволокно (`FiberFilamentRenderer`)** | Камерно-ориентированная 3D-лента (`TRANSLUCENT_CULL_NO_DEPTH_WRITE`) шириной `0.004 м` (screen-space clamp `~1.0 px`) по узлам `FiberFilamentSync (0x20)` с микро-отступом `+0.02 м` над блоками. Базовый цвет `RGBA(215, 228, 240, 32)` (`alpha 0.10–0.20` — почти невидима!), при скользящем солнце/фаре `abs(dot(tangent, halfVec)) < 0.25` вспышка серебристого блика до `alpha = 0.42`. При обрыве — затухание за `8 с`. | нет | Узлы плавно ложатся на верхние грани блоков (`sampleWorldSurfaceY + 0.02`). |

### 3. Анти-чит пост-шейдер помех `s0_uav_signal.fsh` (`UavSignalData` — 3 `vec4`, 48 байт)
- **Не трогает 57-`vec4` `Sector0ShaderData` и существующие `cinema_*.json`!**
- `post_effect/uav_signal.json`: `s0_uav_signal` (`In` = `minecraft:main`, `uniforms.UavSignalData` = `U0, U1, U2`) → `uav_out` → `minecraft:post/blit` → `minecraft:main`.
- `U0 = (signalMode [0=off,1=analogFpv,2=digitalHd,3=lancetCam], linkQ [0..1], jammerInt [0..1], fiberFlag [0|1])`
- `U1 = (vSyncRollPhase, freezeHold01 [0..1], flirFeed01 [0..1], scanlineStrength [0..1])`
- `U2 = (timeSec, vignetteStr, thermalGain, reserved)`
- **Режим 1 (Аналоговый FPV):** при `fiberFlag > 0.5` только `5%` сканлайны + виньетка `0.12` (кристальная картинка!). При радио (`bad = 1 - linkQ`): бегущая полоса V-sync tear, PAL/NTSC хроматический сдвиг R/B + сброс цветности в ч/б при `bad > 0.55`, **крупнозернистый пиксельный RF-«снег» по сетке `floor(gl_FragCoord.xy / 2.0)`** (когерентно с Minecraft!).
- **Режим 2/3 (Цифровой HD `Mavic`/`Puma`/`Lancet`):** квадратные **`16×16` / `32×32` px H.264 макроблоки** со сдвигом тайлов и битыми зелёно-пурпурными YUV-блоками при `bad > 0.55`, растянутые полосы сорванных строк при `linkQ < 0.25` и затемнённый стоп-кадр при `< 0.05`.
- **Порядок в `GameRendererMixin`:** `cinema_*` (или `flir.json` если FLIR активен на Puma/Mavic) → **`sector0:uav_signal` ВСЕГДА последним при `UavCameraState.isActive()` (даже при `ShaderTier.OFF`!)**.

### 4. Волновая акустика и 12 недостающих `.ogg` звуков
- **`AcousticTrackBuffer` + `RetardedLoopSound` (на базе `VehicleLoopSound`):** кольцевой буфер `6.4 с` (`128` сэмплов) позиций каждого БПЛА → 2-шаговый решатель запаздывающего времени $t_e = t - \|\vec{p}(t_e) - \vec{p}_{\text{listener}}\| / 343.0$ → звук играет из видимой с задержкой точки $\vec{p}(t_e)$ с честным Доплером $f / f_0 = 1 / (1 - v_{\text{rad}} / 343.0)$ (зажатым в `[0.55, 1.85]`).
- **Приглушение внешнего мира оператора:** пока `UavCameraState.isActive()`, `Sector0AudioEngine` умножает внешние звуки вокруг тела оператора на `0.25` (`-12 дБ`) — оператор всё равно слышит близкие шаги и прилёты!
- **12 новых `.ogg` (ElevenLabs, моно `44100 Hz`, `96 kbps` Vorbis, `-16 LUFS`):** `uav/puma_motor_loop.ogg`, `uav/lancet_dive_whine.ogg`, `uav/fpv_scream_loop.ogg`, `uav/mavic_buzz_loop.ogg`, `uav/catapult_launch.ogg`, `uav/drop_servo_click.ogg`, `ew/radio_static_loop.ogg`, `ew/signal_lost_beep.ogg`, `grenade/pin_pull.ogg`, `grenade/spoon_pop.ogg`, `grenade/bounce.ogg`, `grenade/frag_blast.ogg`.

---

# ЧАСТЬ B. Карта файлов и пошаговый TDD-план (15 задач, 5 фаз)

## File Structure

**Новые JSON-конфиги (ассеты):**
- `assets/uav/{rq20_puma,lancet_3,fpv_quad_10,mavic_3t}/*.uav.json` (4 файла по схеме `shahed_136.uav.json`)
- `assets/uav/lancet_3_catapult/lancet_3_catapult.launcher.json` (по схеме `shahed_launcher_rail.launcher.json`)
- `assets/ordnance/{pg7vl_warhead,og7v_warhead,fiber_spool_module,vog_17_drop,hedp_drop_mun,m67_frag_grenade,f1_frag_grenade}/*.ordnance.json` (7 файлов)

**Rust (`crates/`):**
- Create: `crates/sector0_data/src/uav.rs` — структуры `UavSpec`, `LauncherSpec`, `OrdnanceSpec`, парсеры и каталог.
- Modify: `crates/sector0_data/src/lib.rs`, `crates/sector0_data/src/validate.rs` — экспорт и `validate_uav_against_geo`, `validate_launcher_against_geo`, `validate_ordnance_against_geo`.
- Modify: `crates/sector0_protocol/src/limits.rs`, `messages.rs`, `codec.rs`, `tests/wire_roundtrip.rs` — опкоды Client `0x0C..0x14`, Server `0x17..0x1A`, `0x1C..0x20`, `0x26`, `UAV_FLAG_*`, `UavFlightPhase`.
- Create: `crates/sector0_ballistics/src/uav_flight.rs` — детерминированная физика Shahed/Puma/Lancet (RATO, L1, орбита, пикирование, `OpticalTerminalLock`, `BurningSpiral`, элевоны).
- Create: `crates/sector0_ballistics/src/quad_flight.rs` — 6-DoF физика FPV (`STABILIZED`/`ACRO`), Mavic (`HoverRecon`), размотка/натяжение/обрыв оптоволокна.
- Create: `crates/sector0_ballistics/src/ew_signal.rs` — расчёт `link_q` (SINR + воксельная окклюзия + клетка Фарадея + 100% иммунитет оптоволокна поверх `sector0_radio::jamming::compute_uav_jamming`).
- Modify: `crates/sector0_ballistics/src/lib.rs`, `damage.rs` — параметризованный оверпрешер, `resolve_vehicle_blast_splash`, `FragmentHitParams` (реальное RHA-пробитие осколков).
- Modify: `crates/sector0_server/src/equipment_items.rs` — регистрация 17 предметов БПЛА/экипировки/БЧ/гранат, стаки, слот головы/второй руки.
- Modify: `crates/sector0_server/src/ew_jammer_plugin.rs` — параболический бросок `ThrownEwJammer` с магнитным прилипанием на броню техники/блоки.
- Create: `crates/sector0_server/src/grenade_plugin.rs` — `m67_frag_grenade` / `f1_frag_grenade` (чека, «варка», бросок, отскоки `e=0.34`, подрыв, выронение при смерти).
- Create: `crates/sector0_server/src/uav_plugin.rs` — `UavCatalog`, `UavLauncher`, `ActiveUav`, `DroppedMunition`, `FiberFilamentTrack`, `FuelFirePatch`, 10 Гц телеметрия, оптический захват, сбросы с воздушным подрывом, интеграция с `TacticalIntelState` и `StrategicCameraView`.
- Modify: `crates/sector0_server/src/ballistics_plugin.rs`, `destruct_plugin.rs`, `npc_plugin.rs`, `intel_plugin.rs`, `vehicle_plugin.rs`, `commands.rs`, `proving_ground.rs`, `lib.rs` — физические осколки (`MAX_ACTIVE_FRAGMENTS = 384`, капсульный хитбокс `0.055–0.075 м`, сфера/воздушный подрыв), калибровка `blast_power`/`tnt_eq`, `SeatDef::is_enclosed`, ПВО-пересечение пуль с `ActiveUav`, команды `/s0 uav`, предустановка на полигоне.

**Java Fabric Client (`client/`):**
- Modify: `client/build.gradle` — копирование `../assets/uav` → `assets/sector0/uav` (без `**/*.bbmodel`).
- Modify: `Sector0Limits.java`, `Sector0Flags.java`, `Sector0Messages.java`, `Sector0Codec.java`, `ClientWorldState.java`, `Sector0ClientMod.java` — зеркало протокола и состояние мира БПЛА/гранат/оптоволокна/огня.
- Create: `client/.../uav/UavAssetRegistry.java`, `UavWorldRenderer.java`, `UavCameraState.java`, `UavMissionScreen.java`, `UavWorkbenchPipRenderer.java`, `UavWorkbenchScreen.java`, `UavLauncherControlScreen.java`, `UavHudOverlay.java`, `UavSignalShaderBridge.java`, `FiberFilamentRenderer.java` — сфокусированный пакет `com.sector0.client.uav` с чётким разделением ответственности.
- Modify: `OrdnanceAssetRegistry.java`, `EquipmentAssetRegistry.java`, `EquipmentWorldRenderer.java`, `Sector0WorldRenderer.java`, `ArtilleryWorldOverlayRenderer.java`, `ArtilleryStrategicCamera.java`, `Sector0Keybinds.java`, `CameraMixin.java`, `GameRendererMixin.java`, `PostPassMixin.java`, `AvatarRendererMixin.java`, `KeyboardInputMixin.java`, `MouseHandlerMixin.java`, `MinecraftMixin.java`, `HudMixin.java`.
- Create: `client/src/main/resources/assets/sector0/shaders/post/s0_uav_signal.fsh`, `post_effect/uav_signal.json`.
- Modify: `DecalTextureAtlas.java` (8 новых `32×32` плиток), `MuzzleBlastPool.java`, `Sector0ParticleEmitter.java`, `Sector0VfxRenderer.java`.
- Create: `client/.../audio/AcousticTrackBuffer.java`, `RetardedLoopSound.java`.
- Modify: `Sector0AudioEngine.java`, `client/src/main/resources/assets/sector0/sounds.json` + 12 новых `.ogg` файлов.

---

## Фаза 1 — Контракты данных, JSON-спеки, протокол и чистая физика (`Tasks 1–3`)

### Task 1: Data Specs (`sector0_data/src/uav.rs`), JSON-файлы и валидация всех 19 `.geo.json`

**Files:**
- Create: `crates/sector0_data/src/uav.rs`
- Create: `assets/uav/rq20_puma/rq20_puma.uav.json`
- Create: `assets/uav/lancet_3/lancet_3.uav.json`
- Create: `assets/uav/lancet_3_catapult/lancet_3_catapult.launcher.json`
- Create: `assets/uav/fpv_quad_10/fpv_quad_10.uav.json`
- Create: `assets/uav/mavic_3t/mavic_3t.uav.json`
- Create: `assets/ordnance/{pg7vl_warhead,og7v_warhead,fiber_spool_module,vog_17_drop,hedp_drop_mun,m67_frag_grenade,f1_frag_grenade}/*.ordnance.json`
- Modify: `crates/sector0_data/src/lib.rs`, `crates/sector0_data/src/validate.rs`
- Test: `crates/sector0_data/tests/uav_roster.rs`

**Interfaces:**
- Consumes: `sector0_data::geo::{parse_geo_json, GeoModel}`
- Produces:
  - `pub enum UavClass { LoiteringHeavy, ReconFixedWing, LoiteringGuided, FpvQuad, HoverReconBomber }`
  - `pub struct UavSpec` (`id`, `display_name`, `nation`, `units_per_meter`, `#[serde(default)] class`, `model` с `flir_engine_heat` / `flir_detect_range_m`, `flight`, `#[serde(default)] quad`, `#[serde(default)] optics`, `#[serde(default)] warhead: Option<UavWarheadDef>`, `hitboxes: Vec<UavHitZoneDef>`, `#[serde(default)] radio_range_m: f32`, `#[serde(default)] ew_susceptibility: f32`, `audio` — 100% обратно совместимо с уже существующим `shahed_136.uav.json`)
  - `pub struct LauncherSpec` (`id`, `uav_id`, `model`, `operation`, `backblast: Option<LauncherBackblastDef>`, `audio`)
  - `pub struct OrdnanceSpec` (`id`, `kind`, `shell_kind`, `caliber_mm`, `pen_0deg_mm`, `pen_60deg_mm`, `explosive_mass_kg`, `blast_energy_frac`, `blast_power`, `blast_radius_m`, `max_crater_depth`, `fuze_time_s: Option<f32>`, `throw_speed_high_mps`, `throw_speed_underhand_mps`, `drag_coeff`, `fragments: Option<FragmentProfileDef>`, `fiber_length_m: Option<f32>`, `required_bones: Vec<String>`)
  - `pub fn parse_uav_spec(&str) -> Result<UavSpec, DataError>`, `parse_launcher_spec`, `parse_ordnance_spec`
  - `pub fn validate_uav_against_geo(&UavSpec, &GeoModel) -> Result<(), Vec<ValidationError>>` (и аналоги для `LauncherSpec`, `OrdnanceSpec`).

- [ ] **Step 1: Написать падающий интеграционный тест `crates/sector0_data/tests/uav_roster.rs`**

```rust
#[test]
fn all_uavs_launchers_and_ordnance_validate_against_geo_assets() {
    for id in ["shahed_136", "rq20_puma", "lancet_3", "fpv_quad_10", "mavic_3t"] {
        let spec = parse_uav_spec(&read_asset(&format!("uav/{id}/{id}.uav.json"))).unwrap();
        let geo = parse_geo_json(&read_asset(&format!("uav/{id}/{id}.geo.json"))).unwrap();
        validate_uav_against_geo(&spec, &geo).unwrap_or_else(|e| panic!("{id}: {e:?}"));
    }
    for id in ["shahed_launcher_rail", "lancet_3_catapult"] {
        let spec = parse_launcher_spec(&read_asset(&format!("uav/{id}/{id}.launcher.json"))).unwrap();
        let geo = parse_geo_json(&read_asset(&format!("uav/{id}/{id}.geo.json"))).unwrap();
        validate_launcher_against_geo(&spec, &geo).unwrap_or_else(|e| panic!("{id}: {e:?}"));
    }
    for id in ["pg7vl_warhead", "og7v_warhead", "fiber_spool_module", "vog_17_drop", "hedp_drop_mun", "m67_frag_grenade", "f1_frag_grenade"] {
        let spec = parse_ordnance_spec(&read_asset(&format!("ordnance/{id}/{id}.ordnance.json"))).unwrap();
        let geo = parse_geo_json(&read_asset(&format!("ordnance/{id}/{id}.geo.json"))).unwrap();
        validate_ordnance_against_geo(&spec, &geo).unwrap_or_else(|e| panic!("{id}: {e:?}"));
    }
}
```

- [ ] **Step 2: Запустить тест и убедиться, что он падает**
  Run: `cargo test -p sector0_data --test uav_roster`
  Expected: FAIL (`uav` module / parsers not defined).

- [ ] **Step 3: Реализовать `crates/sector0_data/src/uav.rs`, валидаторы в `validate.rs` и 12 недостающих JSON-спеков**
  Обеспечить 100% совместимость с уже существующими `shahed_136.uav.json` и `shahed_launcher_rail.launcher.json` (через `#[serde(default)]` для опциональных полей); в новых JSON зафиксировать все паспортные числа из обеих спецификаций и точные имена костей из `.geo.json` (`payload_mount`, `spool_mount`, `drop_mount`, `pin_ring`, `safety_spoon`, `gimbal_yaw`/`gimbal_pitch`, `camera_nose`, `drone_mount`).

- [ ] **Step 4: Прогнать тесты**
  Run: `cargo test -p sector0_data`
  Expected: PASS (включая `abrams_pack`, `vehicle_roster` и `uav_roster`).

- [ ] **Step 5: Commit**
  `git add crates/sector0_data assets/uav assets/ordnance && git commit -m "feat(data): add UAV, launcher, and ordnance spec schemas and geo validators"`

---

### Task 2: Расширение протокола `sector0:v1` в Rust и Java (`0x0C..0x14`, `0x17..0x1A`, `0x1C..0x20`, `0x26`)

**Files:**
- Modify: `crates/sector0_protocol/src/limits.rs`, `messages.rs`, `codec.rs`
- Modify: `crates/sector0_protocol/tests/wire_roundtrip.rs`
- Modify: `client/src/main/java/com/sector0/client/protocol/Sector0Limits.java`, `Sector0Flags.java`, `Sector0Messages.java`, `Sector0Codec.java`
- Modify: `client/src/main/java/com/sector0/client/state/ClientWorldState.java` *(добавить no-op `case ... ignored -> {}` ветки для 10 новых записей `sealed interface ServerMessage` до реализации Task 8, чтобы сборка оставалась зелёной)*
- Test: `client/src/test/java/com/sector0/client/protocol/UavProtocolRoundtripTest.java`

**Interfaces:**
- Consumes: `PROTOCOL_VERSION = 2` в `sector0_protocol` и `Sector0Codec`.
- Produces:
  - Лимиты: `MAX_UAV_WAYPOINTS = 8`, `MAX_UAV_STATES = 16`, `MAX_FIBER_NODES = 96`, `MAX_FUEL_FIRE_PATCHES = 24`, `MAX_PEER_UAV_VISUALS = 32`.
  - Флаги `UAV_FLAG_*` (биты `0..14`: `RATO_ATTACHED`..`ACRO_MODE`) и `UavFlightPhase` (`0..=10`).
  - Client opcodes `0x0C..0x14`: `UavLauncherInteract (0x0C)`, `UavLaunchOrder (0x0D)`, `UavCommand (0x0E)`, `ThrowGrenade (0x0F)`, `UavEquipmentAction (0x10)` (включая `action = 0 ThrowEwJammer`, `1 PlaceLauncher`, `2 HandLaunchPuma`, `3 LaunchQuad`, `4 RecoverUav`, `5 ConfigureDroneLoadout` с полями `drone_id`, `battery_installed`, `payload_id`, `fiber_spool`), `FpvControlInput (0x11)`, `UavGimbalControl (0x12)`, `UavPayloadDrop (0x13)`, `UavCameraSwitch (0x14)`.
  - Server opcodes: `UavLauncherState (0x17)`, `UavSpawn (0x18)`, `UavStateBatch (0x19)`, `UavDespawn (0x1A)`, `GrenadeEvent (0x1C)`, `UavDropProjectile (0x1D)`, `FpvLinkTelemetry (0x1E)`, `FuelFirePatchSync (0x1F)`, `FiberFilamentSync (0x20)`, `PeerUavVisualSync (0x26)`.
  - Расширение `BlastWaveEventMsg::source_kind` валидации с `<= 2` до `<= 5` (`3 = RatoLaunch`, `4 = ShahedDetonation`, `5 = GrenadeBlast`).

- [ ] **Step 1: Написать падающие round-trip и bounds-rejection тесты в `wire_roundtrip.rs` и `UavProtocolRoundtripTest.java`**
  Проверить round-trip всех 19 новых сообщений (включая NaN/Inf reject, `waypoints.len() > 8` reject, `nodes.len() > 96` reject, `link_q` вне `[0, 1]` reject, `cruise_alt_m` вне `[20, 300]` reject, `BlastWaveEvent source_kind = 5`) и перекрёстную байтовую фикстуру Rust ↔ Java для `UavStateBatch` и `FpvLinkTelemetry`.

- [ ] **Step 2: Прогнать тесты (должны упасть)**
  Run: `cargo test -p sector0_protocol` и `./gradlew :client:test --tests "*UavProtocolRoundtripTest"`
  Expected: FAIL.

- [ ] **Step 3: Реализовать кодеки и структуры синхронно в Rust (`codec.rs`) и Java (`Sector0Codec.java`)**
  Строго Big-Endian, явные проверки `validate_finite_*`, `validate_tag_max`, `TrailingBytes`. Ни один старый опкод не менять!

- [ ] **Step 4: Прогнать тесты**
  Run: `cargo test -p sector0_protocol` и `./gradlew :client:test --tests "*Protocol*"`
  Expected: PASS.

- [ ] **Step 5: Commit**
  `git add crates/sector0_protocol client/src/main/java/com/sector0/client/protocol client/src/test/java/com/sector0/client/protocol && git commit -m "feat(protocol): add zero-collision UAV, grenade, fiber, and telemetry messages"`

---

### Task 3: Чистые библиотеки физики полёта, сигнала РЭБ и расширений баллистики (`sector0_ballistics`)

**Files:**
- Create: `crates/sector0_ballistics/src/uav_flight.rs`
- Create: `crates/sector0_ballistics/src/quad_flight.rs`
- Create: `crates/sector0_ballistics/src/ew_signal.rs`
- Modify: `crates/sector0_ballistics/src/lib.rs`, `crates/sector0_ballistics/src/damage.rs`
- Test: `crates/sector0_ballistics/tests/uav_flight_and_ew.rs`

**Interfaces:**
- Consumes: `sector0_data::uav::UavSpec`, `sector0_ballistics::damage::*`.
- Produces:
  - `uav_flight::step_fixed_wing_uav(state: &mut FixedWingUavState, spec: &UavSpec, target_vel: Option<DVec3>, ground_y_m: f64, dt_s: f32) -> FixedWingStepEvents` (фазы `RatoBoost`, `HandLaunchClimb`, `Climb`, `Cruise`, `LoiterOrbit`, `TerminalDive`, `OpticalTerminalLock`, `BurningSpiral`, расчёт `elevon_left_rad`/`elevon_right_rad` и GPS CEP drift `3 м → 18 м` от `jammer_intensity`).
  - `quad_flight::step_quad_uav(state: &mut QuadUavState, input: QuadPilotInput, dt_s: f32) -> QuadStepEvents` (`Stabilized`, `Acro`, `HoverRecon`, `FailsafeRthOrHover`, накопление длины нити `fiber_used_m`, проверка лимита `1800 м` и перегиба `>= 165°` @ `> 14 м/с` за `0.6 с`).
  - `ew_signal::compute_uav_link_quality(input: &UavLinkQuery) -> UavLinkResult { link_q: f32, jammer_intensity_01: f32, signal_tier: u8 }` (при `fiber_optic && !fiber_snapped` → строго `(1.0, 0.0, 1)`; учитывает `n_occ_op`, `operator_enclosed_in_armor` `×0.55`, и `j_total` из `EwJammerRegistry::query_uav_jamming`!).
  - `damage::resolve_vehicle_blast_splash(spec, anim_pose, vehicle_state, blast_origin, tnt_eq_kg, blast_radius_m, plate_max_mm, reach_m) -> BlastSplashOutcome` (близкие разрывы `3–12 м`: срыв гусениц/шин/оптики/ДЗ + пролом тонкобронных `<= 20 мм` + оверпрешер тонких крыш `<= plate_max_mm` при прямом ударе + поражение экипажа в открытых местах `seat.is_enclosed == false`!).
  - `damage::FragmentHitParams { mass_g: f32, speed_mps: f32, rha_pen_mm: f32 }` в `resolve_fragment_vehicle_hit` (рикошет `0` урона при `rha_pen_mm < eff_armor_mm`, честное пробитие тонкой брони `<= 18 мм` и открытых модулей/шин).

- [ ] **Step 1: Написать падающие unit-тесты `crates/sector0_ballistics/tests/uav_flight_and_ew.rs`**
  Проверить:
  1. `shahed_136`: `RatoBoost` `0.45 с → 38 ± 1 м/с`, `LoiterOrbit` держит `R = 120 ± 5 м`, `TerminalDive 48°` разгоняется до `72–84 м/с`.
  2. `lancet_3`: `OpticalTerminalLock` поражает движущуюся цель (`10 м/с`) с промахом `< 0.8 м`.
  3. `fpv_quad_10`: радио разгоняется до `33–35 м/с`, оптоволокно до `25–27 м/с`, обрыв строго при `fiber_used_m >= 1800.0`, обрыв при резком перегибе `170°` @ `18 м/с` после `0.65 с` натяжения (`Review Focus #4`).
  4. `ew_signal`: оптоволокно на `2 м` от активного РЭБ даёт `link_q == 1.0`; радио-FPV на `15 м` даёт `link_q < 0.05` (`Tier 5`); `operator_enclosed_in_armor == true` режет `S_ctrl` на `45%`.
  5. `damage`: `M67` осколок (`7 мм` RHA) отскакивает от `80 мм` лба Abrams (`0` урона экипажу); `Shahed` `45 кг` в `7 м` срывает гусеницу/оптику без убийства закрытого экипажа, а прямое попадание в `45 мм` крышу даёт `overpressure_kill`; открытый экипаж (`is_enclosed == false`) получает урон от близкого разрыва.

- [ ] **Step 2: Запустить тест и убедиться, что он падает**
  Run: `cargo test -p sector0_ballistics --test uav_flight_and_ew`
  Expected: FAIL.

- [ ] **Step 3: Реализовать `uav_flight.rs`, `quad_flight.rs`, `ew_signal.rs` и расширения `damage.rs`**
  Сохранить существующую сигнатуру `resolve_fragment_vehicle_hit` (или добавить `resolve_fragment_vehicle_hit_with_params` и вызвать из неё со стандартными параметрами), чтобы не сломать существующие тесты.

- [ ] **Step 4: Прогнать все тесты `sector0_ballistics`**
  Run: `cargo test -p sector0_ballistics`
  Expected: PASS.

- [ ] **Step 5: Commit**
  `git add crates/sector0_ballistics && git commit -m "feat(ballistics): add UAV/quad flight, EW RF link model, and blast/fragment armor damage"`

---

## Фаза 2 — Серверные осколки, экипировка, гранаты, метаемый РЭБ и симуляция БПЛА (`Tasks 4–7`)

### Task 4: Физические осколки (`384` пул, капсульный хитбокс), калибровка взрывов и `FuelFirePatch`

**Files:**
- Modify: `crates/sector0_server/src/ballistics_plugin.rs`, `destruct_plugin.rs`, `npc_plugin.rs`
- Test: `crates/sector0_server/tests/fragments_and_blast_e2e.rs`

**Interfaces:**
- Consumes: `sector0_ballistics::damage::{resolve_vehicle_blast_splash, FragmentHitParams}`, `sector0_data::uav::FragmentProfileDef`.
- Produces:
  - `pub struct CustomFragmentBurst { origin: DVec3, normal: DVec3, spherical: bool, profile: FragmentProfileDef, owner_entity: Option<Entity>, team_id: u8 }` (ресурс-очередь `PendingFragmentBursts` в `ballistics_plugin.rs`).
  - `pub struct FuelFirePatch { id: u32, pos: DVec3, radius_m: f32, remaining_s: f32, dps: f32 }` + ресурс `ActiveFuelFirePatches` (синк `0x1F` `FuelFirePatchSync` при создании/удалении и DoT `14 DPS` пехоте/NPC).
  - Расширение `ExplosionRequest`: опциональные `tnt_eq_kg_override: Option<f32>`, `blast_source_kind: u8`, `overpressure_plate_max_mm: f32`, `overpressure_reach_m: f32`, `spawn_fuel_fire_count: u8`.

- [ ] **Step 1: Написать падающий E2E-тест `crates/sector0_server/tests/fragments_and_blast_e2e.rs`**
  Проверить:
  1. `1`-блоковая воксельная стена полностью блокирует `55` сферических осколков `M67` (`0` урона игроку/NPC за стеной).
  2. На открытой площадке в `12 м` от `F-1` (`72` осколка, капсульный радиус `0.06 м`) физические осколки реально попадают в NPC/игрока с корректной `BodyZone` (голова/торс/ноги по высоте).
  3. Взрыв `Shahed` (`blast_power = 14.5`, `max_crater_depth = 5`) создаёт воронку глубже `3` блоков, `4..7` `FuelFirePatch`, и наносит `resolve_vehicle_blast_splash` танку в `7 м` без убийства закрытого экипажа (`is_enclosed == true`).
  4. Малый заряд `VOG-17` (`0.020 кг` `W_blast`) шлёт `BlastWaveEvent` с честным `tnt_eq_kg = 0.020` (не зажимается к `0.25`!) и не вырывает глубокую воронку.

- [ ] **Step 2: Прогнать тест (должен упасть)**
  Run: `cargo test -p sector0_server --test fragments_and_blast_e2e`
  Expected: FAIL.

- [ ] **Step 3: Реализовать `PendingFragmentBursts`, капсульный хитбокс осколков (`MAX_ACTIVE_FRAGMENTS = 384`, `FRAGMENT_MAX_AGE_S = 1.60`), снятие жёсткого `0.25 kg` / `[2.5, 12.5]` потолка для кастомных взрывов и `FuelFirePatch`**
  Сохранить точное поведение танковых снарядов (старые тесты `artillery_mlrs_e2e`, `ew_jammer_e2e` остаются зелёными!).

- [ ] **Step 4: Прогнать тесты**
  Run: `cargo test -p sector0_server --test fragments_and_blast_e2e --test artillery_mlrs_e2e`
  Expected: PASS.

- [ ] **Step 5: Commit**
  `git add crates/sector0_server/src/ballistics_plugin.rs crates/sector0_server/src/destruct_plugin.rs crates/sector0_server/src/npc_plugin.rs crates/sector0_server/tests/fragments_and_blast_e2e.rs && git commit -m "feat(server): upgrade physical fragments, blast calibration, vehicle splash, and fuel fires"`

---

### Task 5: Реестр предметов экипировки, метаемый магнитный РЭБ и серверный плагин пехотных гранат (`grenade_plugin.rs`)

**Files:**
- Modify: `crates/sector0_server/src/equipment_items.rs`, `crates/sector0_server/src/ew_jammer_plugin.rs`, `crates/sector0_server/src/lib.rs`, `crates/sector0_server/src/commands.rs`
- Create: `crates/sector0_server/src/grenade_plugin.rs`
- Test: `crates/sector0_server/tests/grenade_and_thrown_ew_e2e.rs`

**Interfaces:**
- Consumes: `PendingFragmentBursts`, `ExplosionRequest`, `ThrowGrenadeMsg (0x0F)`, `UavEquipmentActionMsg (0x10)`, `EwJammerRegistry`.
- Produces:
  - Все 18 констант `ITEM_ID_*` (включая `ITEM_ID_UAV_BATTERY`) в `equipment_items.rs` + `give_equipment_item_with_count(id, count)` + `player_has_item_anywhere(id)` (проверка хотбара, инвентаря и слота шлема для `fpv_goggles`!) + `consume_equipment_item` для честного расхода/возврата модулей при сборке дрона.
  - `ThrownEwJammer` (компонент/ресурс в `ew_jammer_plugin.rs`): бросок `7.5 м/с` по параболе → при контакте с OBB техники мгновенно вызывает логику магнитного крепления к кости (`VehicleMounted`, `65 м`, генератор!), при контакте с блоком — `GroundDeployed` (`55 м`)!
  - `GrenadePlugin` (`grenade_plugin.rs`): стейт-машина в руке (`PinPulled` / `Cooking { remaining_s }`), физика полёта и отскоков (`e_rest = 0.34`, трение `0.24` бетон/броня vs `0.52` грунт), рассылка `GrenadeEvent (0x1C)`, автовыброс сваренной гранаты при смерти/дауне игрока (`Review Focus #1`), подрыв `M67` (`55` оск., `4.2 с`) и `F-1` (`72` оск., `3.8 с`).

- [ ] **Step 1: Написать падающий E2E-тест `crates/sector0_server/tests/grenade_and_thrown_ew_e2e.rs`**
  Проверить:
  1. `ThrowGrenade`: `StartPinPull → CancelPin` не тратит гранату; `StartPinPull → StartCook (1.5 с) → ThrowHigh` отскакивает от стены (`GrenadeEvent::Bounce`) и взрывается ровно через `remaining_fuze_s` с `55` (`M67`) / `72` (`F-1`) осколками.
  2. Смерть/переход в `Downed` во время `Cooking` немедленно спавнит падающую активную гранату в точке игрока, которая честно детонирует (`Review Focus #1`).
  3. `UavEquipmentAction(ThrowEwJammer)` запускает параболический бросок `7.5 м/с`, который при попадании в стоящий в `5.0 м` Abrams магнитится на башню (`placement_mode = VehicleMounted`, `radius_m = 65.0`, `EXT_FLAG_EW_JAMMER_MOUNTED`), а при попадании в пол — переходит в `GroundDeployed` (`55.0 м`).

- [ ] **Step 2: Прогнать тест (должен упасть)**
  Run: `cargo test -p sector0_server --test grenade_and_thrown_ew_e2e`
  Expected: FAIL.

- [ ] **Step 3: Реализовать `equipment_items.rs`, параболический бросок в `ew_jammer_plugin.rs`, `grenade_plugin.rs` и команды `/s0 uav give <item>`**
  Не трогать логику `0x18 EwJammerMountAction`, чтобы `ew_jammer_e2e` и `radio_comms_e2e` оставались 100% зелёными.

- [ ] **Step 4: Прогнать тесты**
  Run: `cargo test -p sector0_server --test grenade_and_thrown_ew_e2e --test ew_jammer_e2e`
  Expected: PASS.

- [ ] **Step 5: Commit**
  `git add crates/sector0_server && git commit -m "feat(server): add UAV equipment items, thrown magnetic EW jammer, and frag grenade physics"`

---

### Task 6: Ядро `uav_plugin.rs` — пусковые (`Shahed`, `Lancet`), самолётные БПЛА (`Shahed`, `Puma`, `Lancet`), ПВО и разведка

**Files:**
- Create: `crates/sector0_server/src/uav_plugin.rs`
- Modify: `crates/sector0_server/src/ballistics_plugin.rs`, `intel_plugin.rs`, `vehicle_plugin.rs`, `lib.rs`
- Test: `crates/sector0_server/tests/uav_fixed_wing_e2e.rs`

**Interfaces:**
- Consumes: `uav_flight.rs`, `ew_signal.rs`, `EwJammerRegistry::query_uav_jamming`, `TacticalIntelState`, `StrategicCameraView`, `PendingBackblasts`, `PendingFragmentBursts`, `ExplosionRequest`.
- Produces:
  - `pub struct UavPlugin` (зарегистрирован в `Sector0ServerPlugin`).
  - Ресурсы `UavCatalog` (загружает все 5 `.uav.json`, 2 `.launcher.json`, 7 `.ordnance.json`), `UavRegistry` (`launchers`, `active_uavs`, лимит `MAX_UAV_STATES = 16`, до `4` на команду/игрока).
  - Обработка `0x0C` (`UavLauncherInteract`), `0x0D` (`UavLaunchOrder`), `0x0E` (`UavCommand`), `0x10` (`PlaceLauncher`, `HandLaunchPuma`), `0x12` (`UavGimbalControl`: `Puma` `GroundLock` / `LrfLaserPing` → `intel.record_laser_spot` + `Lancet` `RequestOpticalLock`), `0x14` (`UavCameraSwitch`).
  - Константы `UNIT_KIND_RECON_UAV = 4`, `UNIT_KIND_LOITERING_UAV = 5`, `UNIT_KIND_EW_JAMMER = 6` в `intel_plugin.rs` + добавление БПЛА в `TacticalMapSnapshotMsg (0x12)`.
  - ПВО-проверка пуль/снарядов против 4–5 зон OBB `ActiveUav` в `step_projectiles`: `airburst_warhead`, `wing_break_spiral`, `engine_kill_spiral`, `gimbal_blind`.

- [ ] **Step 1: Написать падающий E2E-тест `crates/sector0_server/tests/uav_fixed_wing_e2e.rs`**
  Проверить:
  1. `shahed_launcher_rail` + `UavLaunchOrder` → `RatoBoost (0.45 с)` + `BackblastEvent` → `Cruise` по `WP1..WP2` → `LoiterOrbit` → `UavCommand(DiveNow)` → `TerminalDive` → взрыв `45 кг` по цели; попадание пуль `12.7 мм` в `warhead_nose` взрывает БЧ в воздухе (`AirburstWarheadHit`), а в `wing_left` переводит в `BurningSpiral`.
  2. `rq20_puma`: `HandLaunchPuma` → орбита → `UavGimbalControl(LrfLaserPing)` создаёт `LaserSpotBlip` в `TacticalIntelState`; `SpotTargetRequest` из гимбала ставит `10 с` маркер врага на `TacticalMapSnapshot`.
  3. `lancet_3` + `lancet_3_catapult`: старт без `BackblastEvent`, захват `RequestOpticalLock` по Abrams под включённым `ew_jammer_dome` → `link_q` падает до `0.0`, **но дрон продолжает пикирование и попадает в танк** (`Review Focus #3`); если между ними стоит `ActiveSmokeCloud`, `OpticalLock` немедленно срывается!

- [ ] **Step 2: Прогнать тест (должен упасть)**
  Run: `cargo test -p sector0_server --test uav_fixed_wing_e2e`
  Expected: FAIL.

- [ ] **Step 3: Реализовать `uav_plugin.rs` (пусковые + Shahed/Puma/Lancet), ПВО-хитбоксы в `ballistics_plugin.rs`, `UNIT_KIND_*` в `intel_plugin.rs` и интеграцию `StrategicCameraView` для живой камеры БПЛА**
  При получении урона/контузии `>= 0.45`/смерти/посадке в технику оператором немедленно сбрасывать активную камеру (`UAV_FLAG_OPERATOR_LIVE = 0` + отправка `FpvLinkTelemetry (0x1E)` с `uav_id = 0` для гарантированного автовыхода клиента).

- [ ] **Step 4: Прогнать тесты**
  Run: `cargo test -p sector0_server --test uav_fixed_wing_e2e`
  Expected: PASS.

- [ ] **Step 5: Commit**
  `git add crates/sector0_server && git commit -m "feat(server): implement Shahed-136, RQ-20 Puma, Lancet-3, launchers, AA hitboxes, and optical lock"`

---

### Task 7: Квадрокоптеры в `uav_plugin.rs` (`fpv_quad_10` Радио/Волокно + `mavic_3t` сбросы/Airburst), полигон и `/s0 uav`

**Files:**
- Modify: `crates/sector0_server/src/uav_plugin.rs`, `commands.rs`, `proving_ground.rs`
- Test: `crates/sector0_server/tests/uav_quads_and_fiber_e2e.rs`

**Interfaces:**
- Consumes: `quad_flight.rs`, `ew_signal.rs`, `EwJammerRegistry::query_uav_jamming`, `PendingFragmentBursts`, `ExplosionRequest`.
- Produces:
  - `PreppedDroneLoadouts` (ресурс в `uav_plugin.rs`): обработка `UavEquipmentAction::ConfigureDroneLoadout` — сервер валидирует инвентарь игрока, честно забирает/возвращает `uav_battery`, `pg7vl_warhead`/`og7v_warhead`/`fiber_spool_module` и сбросы `Mavic`, и запускает дрон строго с собранной в 3D-верстаке конфигурацией (запуск без `battery_installed` отклоняется!).
  - `fpv_quad_10` (проверка наличия `fpv_controller` + `fpv_goggles` + установленного АКБ в `PreppedDroneLoadouts`, взведение `>= 15 м` & `0.08 с`, `pg7vl_warhead` `500 мм` HEAT / `og7v_warhead` `60` оск., `fiber_spool_module` с трекингом узлов `FiberFilamentSync (0x20)`, провисанием на воксели, обрывом от взрыва/гусениц/угла/лимита `1800 м`).
  - `mavic_3t` (`mavic_rc`, `ManualHoverRecon`, сброс `UavPayloadDrop (0x13)` заблокирован при `link_q < 0.25`, `UavDropProjectile (0x1D)`: `2× vog_17_drop`, `1× hedp_drop_mun` `58 мм` HEAT по крыше МТО, `1× m67`/`f1` с таймером «стаканчика» и **воздушным подрывом с `65–78 м`**!, возврат `RTH` и подбор `RecoverUav`).
  - `10 Гц` рассылка `FpvLinkTelemetry (0x1E)` и `PeerUavVisualSync (0x26)` (включая `fpv_goggles` на глазах при пилотировании).
  - Полигон (`proving_ground.rs`): предустановленная полевая позиция `shahed_launcher_rail` рядом со стартом (`[-14, -60, 6]`), вражеский танк под активным `ew_jammer_dome` для QA и команды `/s0 uav (give|spawn_launcher|strike|status)`.

- [ ] **Step 1: Написать падающий E2E-тест `crates/sector0_server/tests/uav_quads_and_fiber_e2e.rs`**
  Проверить:
  1. Радио-`fpv_quad_10` теряет сигнал (`link_q < 0.05`) в `15 м` от танка с `ew_jammer_dome` и падает; оптоволоконный `fpv_quad_10` с `pg7vl_warhead` сохраняет `link_q == 1.00`, пробивает `45 мм` крышу МТО Abrams и наносит урон двигателю; взрыв `blast_power >= 2.0` или проезд гусеницы по узлу нити рвёт волокно (`snapped == true`, `Review Focus #4`).
  2. `fpv_quad_10` не детонирует на расстоянии `5 м` от старта (`< 15 м` предохранитель!).
  3. `mavic_3t` сбрасывает `f1_frag_grenade` с высоты `70 м` → `UavDropProjectile(AirburstDetonate)` на высоте `2–6 м` над землёй; сброс `hedp_drop_mun` по крыше МТО пробивает `45 мм` и вызывает пожар/урон двигателя; сброс заблокирован при `link_q < 0.25`.
  4. Урон/смерть оператора во время полёта FPV/Mavic принудительно выводит из камеры (`Review Focus #1`): `mavic_3t` зависает, `fpv_quad_10` теряет управление.

- [ ] **Step 2: Прогнать тест (должен упасть)**
  Run: `cargo test -p sector0_server --test uav_quads_and_fiber_e2e`
  Expected: FAIL.

- [ ] **Step 3: Дополнить `uav_plugin.rs`, `commands.rs` и `proving_ground.rs`**

- [ ] **Step 4: Прогнать весь Rust workspace**
  Run: `cargo test --workspace`
  Expected: PASS (0 проваленных тестов во всех 8 крейтах!).

- [ ] **Step 5: Commit**
  `git add crates/sector0_server && git commit -m "feat(server): implement FPV radio/fiber quad, Mavic 3T airburst drops, proving ground, and /s0 uav"`

---

## Фаза 3 — Клиентские ассеты, 3D-рендер БПЛА/пусковых и экипировки 1P/3P (`Tasks 8–9`)

### Task 8: `build.gradle`, `UavAssetRegistry`, состояние `ClientWorldState` и 3D-рендер `UavWorldRenderer`

**Files:**
- Modify: `client/build.gradle`
- Create: `client/src/main/java/com/sector0/client/uav/UavAssetRegistry.java`
- Create: `client/src/main/java/com/sector0/client/uav/UavWorldRenderer.java`
- Modify: `client/src/main/java/com/sector0/client/model/OrdnanceAssetRegistry.java`
- Modify: `client/src/main/java/com/sector0/client/state/ClientWorldState.java`
- Modify: `client/src/main/java/com/sector0/client/render/Sector0WorldRenderer.java`
- Test: `client/src/test/java/com/sector0/client/uav/UavAssetAndPoseTest.java`

**Interfaces:**
- Consumes: `GeoModelLoader`, `OrdnanceAssetRegistry`, `Sector0WorldRenderer.emitQuads`, `ThermalGlowColor`, `UavSpawn/StateBatch/Despawn`, `UavLauncherState`, `GrenadeEvent`, `UavDropProjectile`, `FuelFirePatchSync`.
- Produces:
  - `UavAssetRegistry`: загрузка всех 7 моделей из `/assets/sector0/uav/<id>/<id>.geo.json` + `.png`.
  - `UavWorldRenderer.renderWorldUavs(ctx, worldState, uavAssets, ordnanceAssets)` — вызывается в `Sector0WorldRenderer.renderWorld` **ДО строки 484** (`if (vehicles.isEmpty() && projectiles.isEmpty()) return;` — `Review Focus #2`!):
    - Рендер `shahed_launcher_rail` (с `shahed_136` на `drone_mount`, скольжение по `-Z`, диод `control_box`) и `lancet_3_catapult` (с `lancet_3` на `drone_mount`).
    - Рендер всех 5 летящих БПЛА с интерполяцией позы, вращением `propeller`/`rotor_*` (+ диск размытия), элевонами, гимбалами, скрытием `rato_booster`/`vtx_antenna`/сбитых крыльев, дочерним рендером `pg7vl`/`og7v` на `payload_mount`, `fiber_spool_module` на `spool_mount`, сбросов (`scale 0.30`) на `drop_mount`, и `ThermalGlowColor.fromHeat(...)` в `FLIR` (`0.22..0.95`).
    - Рендер летящих гранат `m67`/`f1` и сбросов `vog_17_drop`/`hedp_drop_mun` (вертикальный тангаж `-90°` для `hedp`!).

- [ ] **Step 1: Написать падающий unit-тест `UavAssetAndPoseTest.java`**
  Проверить загрузку всех 7 `uav/*` и всех 7 новых `ordnance/*` с classpath, наличие обязательных костей (`propeller`, `payload_mount`, `spool_mount`, `drop_mount`, `drone_mount`, `pin_ring`, `safety_spoon`), и корректность вычисления матрицы `drone_mount` для `shahed_launcher_rail` (`+18°`) и `lancet_3_catapult` (`+22°`), а также проверку, что `UavWorldRenderer` запускается при пустом списке танков (`Review Focus #2`).

- [ ] **Step 2: Прогнать тест (должен упасть)**
  Run: `./gradlew :client:test --tests "*UavAssetAndPoseTest"`
  Expected: FAIL (`assets/uav` не копируется, классы отсутствуют).

- [ ] **Step 3: Обновить `build.gradle`, `OrdnanceAssetRegistry`, `ClientWorldState`, реализовать `UavAssetRegistry` и `UavWorldRenderer`, подключить в `Sector0WorldRenderer` до L484**

- [ ] **Step 4: Прогнать тесты**
  Run: `./gradlew :client:test`
  Expected: PASS.

- [ ] **Step 5: Commit**
  `git add client && git commit -m "feat(client): add UAV asset registry, world renderer, and modular payload mounts"`

---

### Task 9: 3D-рендер операторской экипировки и гранат в 1-м и 3-м лице (`EquipmentWorldRenderer`, `AvatarRendererMixin`)

**Files:**
- Modify: `client/src/main/java/com/sector0/client/radio/EquipmentAssetRegistry.java`
- Modify: `client/src/main/java/com/sector0/client/radio/EquipmentWorldRenderer.java`
- Modify: `client/src/main/java/com/sector0/client/mixin/AvatarRendererMixin.java`
- Modify: `client/src/main/java/com/sector0/client/mixin/GameRendererMixin.java`
- Test: `client/src/test/java/com/sector0/client/radio/UavEquipmentPoseTest.java`

**Interfaces:**
- Consumes: `EquipmentAssetRegistry`, `PeerUavVisualSync (0x26)`, `GrenadeEvent (0x1C)`, `UavCameraState`.
- Produces:
  - Константы `ID_UAV_TABLET`, `ID_FPV_CONTROLLER`, `ID_FPV_GOGGLES`, `ID_MAVIC_RC`, `ID_M67_GRENADE`, `ID_F1_GRENADE` и прочих переносимых предметов в `EquipmentAssetRegistry`.
  - В `EquipmentWorldRenderer`:
    - 1P и 3P позы для `uav_tablet` (эмиссивный экран), `fpv_controller` (живая анимация `stick_left`/`stick_right` от ввода!), `mavic_rc` (живые стики + яркий FLIR-экран), переносимых БПЛА и пусковых (+ зелёный голографический силуэт установки на блоках для `shahed_launcher_rail` / `lancet_3_catapult`!).
    - Костная 1P/3P анимация гранат `m67_frag_grenade` / `f1_frag_grenade` (вытягивание `pin_ring` за `0.42 с`, скрытие `safety_spoon` при варке + спавн клиентской вращающейся 3D-частицы скобы!).
    - Рендер `fpv_goggles` на голове игрока (`model.head.translateAndRotate(poseStack)` в `Sector0EquipmentLayer`): `-32°` на лбу вне полёта, `0°` прямо на глазах при активном `OPERATOR_LIVE`!
  - В `GameRendererMixin.sector0$hideHandWhileSeated`: скрывать 1P-руки, пока активна живая камера БПЛА (`UavCameraState.isActive()`) или `UavMissionScreen`!

- [ ] **Step 1: Написать падающий тест `UavEquipmentPoseTest.java`**
  Проверить загрузку `uav_tablet`, `fpv_controller`, `fpv_goggles`, `mavic_rc` из `EquipmentAssetRegistry`, вычисление углов `stick_left/stick_right` от ввода `[-1, 1]`, поворот козырька `fpv_goggles` (`-32°` vs `0°`) и смещение `pin_ring` на `t = 0.0 / 0.42 с`.

- [ ] **Step 2: Прогнать тест (должен упасть)**
  Run: `./gradlew :client:test --tests "*UavEquipmentPoseTest"`
  Expected: FAIL.

- [ ] **Step 3: Расширить `EquipmentAssetRegistry`, `EquipmentWorldRenderer`, `AvatarRendererMixin` и `GameRendererMixin`**

- [ ] **Step 4: Прогнать тесты**
  Run: `./gradlew :client:test`
  Expected: PASS.

- [ ] **Step 5: Commit**
  `git add client && git commit -m "feat(client): render UAV tablet, controllers, head-mounted FPV goggles, and animated grenades in 1P/3P"`

---

## Фаза 4 — Камера БПЛА, управление, 3D-планшет, тактильный 3D-верстак дронов, аппаратный пульт пусковой, анти-чит шейдер и HUD (`Tasks 10–13`)

### Task 10: Живая камера БПЛА (`UavCameraState`), `CameraMixin`, `Sector0Keybinds` и полная изоляция ввода на ногах

**Files:**
- Create: `client/src/main/java/com/sector0/client/uav/UavCameraState.java`
- Modify: `client/src/main/java/com/sector0/client/input/Sector0Keybinds.java`
- Modify: `client/src/main/java/com/sector0/client/mixin/CameraMixin.java`
- Modify: `client/src/main/java/com/sector0/client/mixin/KeyboardInputMixin.java`
- Modify: `client/src/main/java/com/sector0/client/mixin/MouseHandlerMixin.java`
- Modify: `client/src/main/java/com/sector0/client/mixin/MinecraftMixin.java`
- Modify: `client/src/main/java/com/sector0/client/mixin/HudMixin.java`
- Test: `client/src/test/java/com/sector0/client/uav/UavCameraAndInputTest.java`

**Interfaces:**
- Consumes: `ClientWorldState`, `FpvLinkTelemetry`, `ConcussionController`, `Sector0Network`.
- Produces:
  - `UavCameraState.shared()`: активный `uavId`, режим камеры (`FPV_CAM`, `MAVIC_GIMBAL`, `PUMA_GIMBAL`, `LANCET_NOSE`), `zoomIndex (0..3)`, `flirActive`, `acroMode`, `nadirMode`, `groundLock`, вычисление `CameraPose(pos, yawDeg, pitchDeg, rollDeg, fovDeg)`, `shouldSuppressVanillaControls()` и реалистичной телеметрии микро-вибрации/бафтинга (`propwashShakeIntensity`, `diveBuffetIntensity`) для `CameraShakeController` (ощущение полёта!).
  - `Sector0Keybinds`: 5 новых `KeyMapping` (`P`, `I`, `,`, `.`, `\`) + контекстный цикл: `20 Гц` отправка `FpvControlInput (0x11)` / `UavGimbalControl (0x12)`, граната (`ЛКМ` hold/release + `ПКМ` cook + `R` cancel), `ПКМ` бросок `ew_jammer_dome` (`0x10`), `ПКМ` бросок `rq20_puma` / установка катапульты / запуск `FPV`/`Mavic`, `Shift+E` смена БЧ, принудительный выход по `Esc`/`I` или урону/контузии `>= 0.45`.
  - `CameraMixin`: перехват **до** ветки `seat == null` (L162) для `UavCameraState` (с 3-осевым `sector0$applyRotationWithRoll` и FOV `105°` FPV / делитель зума `1×..28×`!) И сохранение `ArtilleryStrategicCamera` при открытом `UavMissionScreen` на ногах (`Review Focus #2`).
  - `KeyboardInputMixin` / `MouseHandlerMixin` / `MinecraftMixin` / `HudMixin`: подавление ванильного движения тела, атаки, хотбара и ванильного прицела при `UavCameraState.shared().isActive()` (`Review Focus #5`).

- [ ] **Step 1: Написать падающий тест `UavCameraAndInputTest.java`**
  Проверить: FOV-расчёт (`105°` для FPV, `62° / zoom` для Puma `16×` и Mavic `28×`), отсутствие конфликтов всех 31 `KeyMapping`, блокировку ванильного движения/атаки при `UavCameraState.isActive()` (`Review Focus #5`), и принудительный сброс `UavCameraState` при `concussion01 >= 0.45` или посадке в танк (`Review Focus #1`).

- [ ] **Step 2: Прогнать тест (должен упасть)**
  Run: `./gradlew :client:test --tests "*UavCameraAndInputTest"`
  Expected: FAIL.

- [ ] **Step 3: Реализовать `UavCameraState`, обновить `Sector0Keybinds` и 6 миксинов**

- [ ] **Step 4: Прогнать тесты**
  Run: `./gradlew :client:test`
  Expected: PASS.

- [ ] **Step 5: Commit**
  `git add client && git commit -m "feat(client): add UAV live camera, 3-axis FPV roll, keybinds, and on-foot input isolation"`

---

### Task 11: 3D-планшет планирования маршрутов БПЛА (`UavMissionScreen` поверх `ArtilleryStrategicCamera` & `ArtilleryWorldOverlayRenderer`)

**Files:**
- Create: `client/src/main/java/com/sector0/client/uav/UavMissionScreen.java`
- Modify: `client/src/main/java/com/sector0/client/map/ArtilleryWorldOverlayRenderer.java`
- Modify: `client/src/main/java/com/sector0/client/map/ArtilleryStrategicCamera.java`
- Modify: `client/src/main/java/com/sector0/client/map/ArtilleryMapScreen.java`
- Test: `client/src/test/java/com/sector0/client/uav/UavMissionPlannerTest.java`

**Interfaces:**
- Consumes: `ArtilleryStrategicCamera.shared()`, `ArtilleryWorldOverlayRenderer` (`emitDrapedEllipse`, `emitVerticalBeacon`, `emitCameraRibbon`, `emitGroundRibbon`), `ClientWorldState`, `UavLaunchOrder (0x0D)`, `UavCommand (0x0E)`.
- Produces:
  - `UavMissionScreen`: прозрачный `Screen` (живая наклонная 3D-камера Minecraft через `ArtilleryStrategicCamera` + чанк-стриминг `0x20`!), работающий **на ногах** с `uav_tablet` (`P`) или у пусковой (`E`):
    - Режимы `UAV_STRIKE` (`Shahed-136` `WP1..WP8 → TGT`, `Lancet-3` `WP1..WP4`) и `RECON_ORBIT` (`RQ-20 Puma` `WP1..WP8` / орбита `140–220 м`).
    - ЛКМ — добавить/перетащить `WP_i`/`TGT`, ПКМ по маркеру — удалить, ПКМ drag — вращение камеры, `Q/E` — базовая высота AGL (`40–160 м` / `120–260 м`), `Alt+колесо` — высота отдельной точки `WP_i`, `Tab` — `DIRECT DIVE ↔ LOITER ORBIT`, `Space` — `LAUNCH` / `DIVE NOW`, кнопка `[TAKE CONTROL (I)]` для `Puma`/`Lancet`.
  - В `ArtilleryWorldOverlayRenderer`: вынести защёлку матриц (`latchMatrices`) и рендер 3D-оверлеев маршрутов БПЛА (зелёные/золотые ленты маршрута в небе на заданной высоте AGL + вертикальные столбы привязки к блокам + 3D-окружности орбиты `120 м`/`170 м` + жёлтые предупреждения острого излома `< 45°` + 3D-полусферы активных союзных `ew_jammer_dome` + маркеры БПЛА `UNIT_KIND 4/5/6`) **независимо от наличия `localSeat()`**!

- [ ] **Step 1: Написать падающий тест `UavMissionPlannerTest.java`**
  Проверить: добавление/удаление до `8` `WP` (`Shahed`/`Puma`) и `4` `WP` (`Lancet`), валидацию радиуса разворота `< 45°`, формирование корректного `UavLaunchOrder` для `DirectDive` и `LoiterOrbit`, и работу `ArtilleryWorldOverlayRenderer` при `localSeat().isEmpty()` (`Review Focus #2`).

- [ ] **Step 2: Прогнать тест (должен упасть)**
  Run: `./gradlew :client:test --tests "*UavMissionPlannerTest"`
  Expected: FAIL.

- [ ] **Step 3: Реализовать `UavMissionScreen` и расширить `ArtilleryWorldOverlayRenderer` / `ArtilleryStrategicCamera` / `ArtilleryMapScreen` (отображение новых `UNIT_KIND_4/5/6` и на арт-карте!)**

- [ ] **Step 4: Прогнать тесты**
  Run: `./gradlew :client:test`
  Expected: PASS.

- [ ] **Step 5: Commit**
  `git add client && git commit -m "feat(client): add 3D strategic UavMissionScreen and UAV/EW world overlays"`

---

### Task 12: Тактильный 3D-верстак сборки дронов (`UavWorkbenchScreen` + `UavWorkbenchPipRenderer`) и аппаратный пульт пусковой (`UavLauncherControlScreen`)

**Files:**
- Create: `client/src/main/java/com/sector0/client/uav/UavWorkbenchPipRenderer.java`
- Create: `client/src/main/java/com/sector0/client/uav/UavWorkbenchScreen.java`
- Create: `client/src/main/java/com/sector0/client/uav/UavLauncherControlScreen.java`
- Modify: `client/src/main/java/com/sector0/client/Sector0ClientMod.java` *(регистрация `UavWorkbenchPipRenderer` в `PictureInPictureRendererRegistry` + открыватели экранов)*
- Modify: `client/src/main/java/com/sector0/client/input/Sector0Keybinds.java` *(открытие `UavWorkbenchScreen` по `Shift+ПКМ` / `ПКМ` на дроне без АКБ и `UavLauncherControlScreen` по `E` у рельсы/катапульты)*
- Test: `client/src/test/java/com/sector0/client/uav/UavWorkbenchAndDeckTest.java`

**Interfaces:**
- Consumes: `UavAssetRegistry`, `OrdnanceAssetRegistry`, `EquipmentWorldRenderer.resolveEquipmentBones`, `Pseudo3DUiToolkit`, `TacticalRadioPipRenderer` (единая схема RenderPearl 3D PiP + 3-точечный свет + `PanelTheme.EW_OLIVE_ARMOR`), `UavEquipmentAction (0x10)` (`ConfigureDroneLoadout`), `UavLauncherInteract (0x0C)`, `UavLaunchOrder (0x0D)`, `UavMissionScreen`.
- Produces:
  - `UavWorkbenchPipRenderer` (`PictureInPictureRenderer<UavWorkbenchPipState>`): рендерит вращаемую в 360°/переворачиваемую 3D-модель дрона (`fpv_quad_10`, `mavic_3t`, `rq20_puma`) с установленными модулями на костях `battery` / `payload_mount` / `spool_mount` / `drop_mount` (скрывает `vtx_antenna` при установленном `fiber_spool_module`!), подсветкой доступного посадочного слота (`HOVER_RIM_ARGB`), миниатюрами модулей в боковой панели И перетаскиваемым `ПКМ` 3D-модулем с плавным ростом масштаба (`0.32 → 1.00`, `easeOutBack`), затухающим маятниковым качанием (`pendulumPitch/Roll` от скорости мыши!) и анимацией защёлкивания (`0.20 с` slide-in + микро-отдача корпуса дрона!).
  - `UavWorkbenchScreen`: плавный подъём дрона из правой руки (`0.34 с` / `0.26 с`, `bgDim 0 → 0.56` как у `TacticalRadioScreen`), `ЛКМ`-вращение 360° с полным переворотом вверх дном (`pitch ∈ [-180°, +180°]`), колесо зума (`0.68..1.60`), кнопка `[FLIP 180°]`, полупрозрачная боковая панель совместимых предметов в единой оливково-графитовой гамме, перетаскивание модулей с удержанием **`ПКМ`** на нужный слот дрона (`battery` сверху, `payload_mount`/`spool_mount`/`drop_mount` снизу после переворота!), щелчок `ew.mag_clamp` / `radio.toggle_clunk`, и синхронизация с сервером `ConfigureDroneLoadout`.
  - `UavLauncherControlScreen`: аппаратный пульт полевой ПУ (`shahed_launcher_rail` / `lancet_3_catapult`) в стиле `EwJammerConfigScreen` (`computeBottomRiseTransform`, `Pseudo3DKnob` азимута/высоты, 7-сегментные индикаторы `AZM/ALT/AMMO/WP`, кнопки `3D ROUTE` → `UavMissionScreen`, `DIRECT ↔ LOITER`, `RELOAD`, и 2-фазный тумблер `LAUNCH` с красной защитной крышкой `Pseudo3DGuardedToggle`).

- [ ] **Step 1: Написать падающий тест `UavWorkbenchAndDeckTest.java`**
  Проверить:
  1. Физику вытягивания модуля на `ПКМ`: масштаб плавно растёт `0.32 → ~1.0` с лёгким overshoot, маятник `pendulumRoll/Pitch` реагирует на горизонтальную/вертикальную скорость мыши и затухает к `0`.
  2. Видимость слотов в зависимости от переворота дрона: при `pitch = 0°` (обычное положение) доступен верхний слот `battery`, а при перевороте `pitch = 180°` доступны нижние `payload_mount` / `spool_mount` / `drop_mount`; успешный snap на `payload_mount` формирует корректный `UavEquipmentAction(ConfigureDroneLoadout)` и скрывает `vtx_antenna` при `fiber_spool_module`.
  3. `UavLauncherControlScreen`: 2-фазный тумблер `Pseudo3DGuardedToggle` не запускает `UavLaunchOrder` при закрытой защитной крышке, но отправляет запуск после откидывания крышки и щелчка.

- [ ] **Step 2: Прогнать тест (должен упасть)**
  Run: `./gradlew :client:test --tests "*UavWorkbenchAndDeckTest"`
  Expected: FAIL.

- [ ] **Step 3: Реализовать `UavWorkbenchPipRenderer`, `UavWorkbenchScreen`, `UavLauncherControlScreen` и подключить в `Sector0ClientMod` / `Sector0Keybinds`**

- [ ] **Step 4: Прогнать тесты**
  Run: `./gradlew :client:test`
  Expected: PASS.

- [ ] **Step 5: Commit**
  `git add client && git commit -m "feat(client): add tactile 3D drone assembly workbench and hardware launcher control deck"`

---

### Task 13: Анти-чит пост-шейдер помех `s0_uav_signal.fsh` (`UavSignalData`) и тактические HUD-оверлеи (`UavHudOverlay`)

**Files:**
- Create: `client/src/main/java/com/sector0/client/uav/UavSignalShaderBridge.java`
- Create: `client/src/main/java/com/sector0/client/uav/UavHudOverlay.java`
- Create: `client/src/main/resources/assets/sector0/shaders/post/s0_uav_signal.fsh`
- Create: `client/src/main/resources/assets/sector0/post_effect/uav_signal.json`
- Modify: `client/src/main/java/com/sector0/client/mixin/PostPassMixin.java`
- Modify: `client/src/main/java/com/sector0/client/mixin/GameRendererMixin.java`
- Modify: `client/src/main/java/com/sector0/client/hud/Sector0HudRenderer.java`
- Test: `client/src/test/java/com/sector0/client/uav/UavSignalAndHudTest.java`

**Interfaces:**
- Consumes: `UavCameraState`, `FpvLinkTelemetry (0x1E)`, `ArtilleryStrategicCamera.projectWorldToGui` (для рамки `OpticalLock`), `PostPassMixin`, `GameRendererMixin`.
- Produces:
  - `UavSignalShaderBridge`: 3-`vec4` (`48` байт) `MappableRingBuffer` для UBO `UavSignalData` (`U0..U2`), биндится в `PostPassMixin` если `customUniforms.containsKey("UavSignalData")`; **не трогает `Sector0ShaderData`!**
  - В `GameRendererMixin`: если `UavCameraState.isActive()`:
    1. При `flirActive` на `Puma`/`Mavic` добавляет `FLIR_POST_EFFECT`.
    2. **ВСЕГДА последним** добавляет `UAV_SIGNAL_POST_EFFECT = sector0:uav_signal` (поверх `cinema_*`, поверх `FLIR`, и при `ShaderTier.OFF`!).
  - `UavHudOverlay.render(...)` (вызывается в `Sector0HudRenderer` когда `UavCameraState.isActive()`):
    - **FPV Analog OSD:** перекрестие, компас, режим `STAB`/`ACRO`, `ARMED`/`SAFE`, батарея, шкала `LQ`, предупреждение `! RF INTERFERENCE !` / `NO SIGNAL`; при оптоволокне — `FIBER 1420/1800 m` + шкала `TENSION` + мигающий `! FIBER TENSION !`.
    - **Mavic 3T Nadir Drop HUD:** кратность `1×..28×`, `FLIR`, высота AGL, таймер падения `T_fall`, динамическое кольцо сноса `DRIFT LEAD`, зелёный коридор `AIRBURST OPT: 66–78 m` для `M67`/`F-1`, счётчик сбросов (`2/2 VOG-17` / `1/1 HEDP`).
    - **Lancet-3 Seeker HUD:** перекрестие `1×/2×/4×`, скорость `км/ч`, угол пикирования, проецированная **зелёная рамка `[LOCKED]`** вокруг `optical_lock_world_pos`.
    - **RQ-20 Puma ISR HUD:** `1×..16×`, `FLIR`, `GROUND LOCK`, 3D-координаты `GRID X/Y/Z` от LRF `V`, статус КД отметки `X`.
    - Пехотный HUD вне камеры: компактный индикатор в руках для «варки» гранаты (`PIN PULLED` / `COOKING!`) и статуса `ew_jammer_dome`.

- [ ] **Step 1: Написать падающий тест `UavSignalAndHudTest.java`**
  Проверить:
  1. Упаковку `48`-байтного std140 буфера `UavSignalData` (`fiberFlag = 1.0` форсирует `linkQ = 1.0`, `jammerInt = 0.0`).
  2. Логику выбора пост-эффектов: `sector0:uav_signal` возвращается **при `ShaderTier.HIGH`, при `ShaderTier.OFF` и строго ПОСЛЕ `sector0:flir`**!
  3. Расчёт смещения кольца `DRIFT LEAD` на `Mavic` (`velXZ * tFall * 0.88`) и зелёного коридора `AIRBURST OPT` (`66–78 м`).
  4. Синтаксическую валидность `post_effect/uav_signal.json` (`U0, U1, U2` совпадают с `s0_uav_signal.fsh`).

- [ ] **Step 2: Прогнать тест (должен упасть)**
  Run: `./gradlew :client:test --tests "*UavSignalAndHudTest"`
  Expected: FAIL.

- [ ] **Step 3: Реализовать `UavSignalShaderBridge`, `s0_uav_signal.fsh`, `uav_signal.json`, `UavHudOverlay` и подключить в `PostPassMixin` / `GameRendererMixin` / `Sector0HudRenderer`**

- [ ] **Step 4: Прогнать тесты**
  Run: `./gradlew :client:test`
  Expected: PASS.

- [ ] **Step 5: Commit**
  `git add client && git commit -m "feat(client): add standalone anti-cheat UAV signal post-shader and tactical UAV HUDs"`

---

## Фаза 5 — Minecraft pixel-art VFX, оптоволоконная нить, волновая акустика, звуки и сквозной QA (`Tasks 14–15`)

### Task 14: Minecraft pixel-art VFX (`DecalTextureAtlas` 8 новых плиток), `FiberFilamentRenderer` и профили взрывов

**Files:**
- Modify: `client/src/main/java/com/sector0/client/vfx/DecalTextureAtlas.java`
- Modify: `client/src/main/java/com/sector0/client/vfx/MuzzleBlastPool.java`
- Modify: `client/src/main/java/com/sector0/client/vfx/Sector0ParticleEmitter.java`
- Modify: `client/src/main/java/com/sector0/client/vfx/Sector0VfxRenderer.java`
- Create: `client/src/main/java/com/sector0/client/uav/FiberFilamentRenderer.java`
- Test: `client/src/test/java/com/sector0/client/vfx/UavVfxAndFiberTest.java`

**Interfaces:**
- Consumes: `UavDespawn (0x1A)`, `GrenadeEvent (0x1C)`, `UavDropProjectile (0x1D)`, `FuelFirePatchSync (0x1F)`, `FiberFilamentSync (0x20)`, `Sector0ShaderBridge.addPointLight`.
- Produces:
  - 8 новых значений `MuzzleBlastPool.SpriteKind` в строках `2..3` (`PIXEL_FLASH`, `AIRBURST_STAR`, `SHAPED_JET`, `FRAG_SPARK`, `VOXEL_FLAME`, `PROP_DUST`, `EW_PULSE`, `RATO_PLUME`) с процедурной `32×32` пиксельной отрисовкой `GL_NEAREST` в `DecalTextureAtlas`.
  - Масштабируемые эмиттеры в `Sector0ParticleEmitter`: `emitGrenadeDetonation(pos, normal, airburst, grenadeId)`, `emitShapedChargeStrike(pos, normal, warheadId)`, `emitShahedTwoStageExplosion(pos, normal, airburst)`, `emitRatoLaunchPlume(pos, dir)`, `emitPropwashDust(pos, aglM)`, `tickFuelFirePatches(dtS)` (кубические языки `VOXEL_FLAME` + `addPointLight 12 м`).
  - `FiberFilamentRenderer.render(ctx, worldState)`: 1-пиксельная полупрозрачная лента (`alpha 0.10–0.20`, солнечный блик до `0.42` по `abs(dot(tangent, halfVec)) < 0.25`, отступ `+0.02 м` над блоками).

- [ ] **Step 1: Написать падающий тест `UavVfxAndFiberTest.java`**
  Проверить: ненулевые пиксели и уникальные тайл-индексы всех 16 слотов `DecalTextureAtlas` (`0..15`), корректный масштаб света (`18 м` граната vs `26 м` PG-7VL vs `34 м` KZ-6 vs `75 м` Shahed), и расчёт альфы блика оптоволокна (`0.14` в тени → `0.42` при скользящем солнце).

- [ ] **Step 2: Прогнать тест (должен упасть)**
  Run: `./gradlew :client:test --tests "*UavVfxAndFiberTest"`
  Expected: FAIL.

- [ ] **Step 3: Реализовать 8 новых `GL_NEAREST` плиток, профили взрывов/RATO/огня/пыли винтов и `FiberFilamentRenderer` (подключить в `Sector0VfxRenderer`)**

- [ ] **Step 4: Прогнать тесты**
  Run: `./gradlew :client:test`
  Expected: PASS.

- [ ] **Step 5: Commit**
  `git add client && git commit -m "feat(vfx): add Minecraft pixel-art UAV/grenade VFX sprites, Shahed fireball, and fiber filament renderer"`

---

### Task 15: 12 новых `.ogg` SFX (ElevenLabs), волновая акустика (`AcousticTrackBuffer` + `RetardedLoopSound`) и сквозной полигонный QA

**Files:**
- Create: `client/src/main/java/com/sector0/client/audio/AcousticTrackBuffer.java`
- Create: `client/src/main/java/com/sector0/client/audio/RetardedLoopSound.java`
- Create: `client/src/main/resources/assets/sector0/sounds/{uav,ew,grenade}/*.ogg` (12 моно Vorbis файлов `44100 Hz`, `96 kbps`, `-16 LUFS`)
- Modify: `client/src/main/resources/assets/sector0/sounds.json`
- Modify: `client/src/main/java/com/sector0/client/audio/Sector0AudioEngine.java`
- Test: `client/src/test/java/com/sector0/client/audio/WaveAcousticsTest.java`

**Interfaces:**
- Consumes: `ClientWorldState` (треки БПЛА, события пусков/гранат/сбросов/РЭБ), `FpvLinkTelemetry`, `UavCameraState`, `ConcussionAudioMixer`, `VehicleLoopSound`.
- Produces:
  - `AcousticTrackBuffer` (`128` слотов / `6.4 с`): `recordSample(tSec, pos, vel)` и `solveRetardedEmission(nowSec, listenerPos)` (2-шаговый решатель запаздывания $t_e$ + расчёт Доплера $1 / (1 - v_{\text{rad}} / 343.0)$).
  - `RetardedLoopSound` (наследник/аналог `VehicleLoopSound`): 3D-лупы для `shahed_engine_loop`/`shahed_dive_scream`, `puma_motor_loop`, `lancet_dive_whine`, `fpv_scream_loop` (pitch × газ `0.80..1.45×`!), `mavic_buzz_loop`.
  - Подключение всех 23 звуков UAV/EW/гранат/акустики (`11` уже лежащих на диске: `4` Shahed + `1` UI launch beep + `3` ballistics + `3` EW; плюс `12` новых; + недостающие 7 записей `uav.*`/`ballistics.shrapnel_*`/`ui.uav_launch_beep` в `sounds.json` если отсутствуют в ветке) в `Sector0AudioEngine`, не-позиционный луп `ew.radio_static_loop` (громкость по `1 - link_q`!) и `-12 дБ` (`0.25×`) приглушение звуков вокруг тела оператора, пока `UavCameraState.isActive()`.

- [ ] **Step 1: Написать падающий тест `WaveAcousticsTest.java`**
  Проверить:
  1. `AcousticTrackBuffer`: при `v = 51 м/с` и `d = 800 м` 2-шаговый решатель сходится с ошибкой `< 5 мс`, а Доплер даёт `1.175 ± 0.01×` на сближении и `0.871 ± 0.01×` на удалении.
  2. Наличие всех 23 UAV/EW/grenade/shrapnel/acoustics ключей в `sounds.json` и соответствующих `.ogg` файлов в ресурсах.
  3. Множитель приглушения `0.25` при `UavCameraState.isActive()`.

- [ ] **Step 2: Прогнать тест (должен упасть)**
  Run: `./gradlew :client:test --tests "*WaveAcousticsTest"`
  Expected: FAIL.

- [ ] **Step 3: Сгенерировать 12 недостающих `.ogg` (ElevenLabs + ffmpeg нормализация `-16 LUFS`, `44100 Hz` моно Vorbis), прописать в `sounds.json`, реализовать `AcousticTrackBuffer`, `RetardedLoopSound` и подключить всё в `Sector0AudioEngine.java`**

- [ ] **Step 4: Полная проверка сборки, тестов и живого полигонного QA (`sector0-qa`)**
  1. Run: `cargo test --workspace` → Expected: 100% PASS.
  2. Run: `./gradlew :client:test` → Expected: 100% PASS.
  3. Живой QA на полигоне (день + ночь, `ShaderTier.HIGH` + `ShaderTier.OFF` + `FLIR`):
     - Пуск `Shahed-136` с `uav_tablet` (`WP1..WP2 → TGT`), проверка RATO, 30-м пиксельного гриба, `75 м` света, `FuelFirePatch`, контузии на ногах и `0` контузии в Abrams.
     - Ручной бросок `RQ-20 Puma`, орбита `170 м`, отметка `X` + лазер `V`.
     - Старт `Lancet-3` с катапульты, `Optical Lock` по танку под `ew_jammer_dome` (доводит сквозь помехи!) и срыв по дыму `G`.
     - Бросок `ew_jammer_dome` по `ПКМ` на крышу башни танка → глушение радио-FPV (`s0_uav_signal.fsh` работает при `HIGH`, `OFF` и `FLIR`!) → прорыв оптоволоконного FPV с `PG-7VL` в крышу МТО (еле заметная нить на крышах!).
     - Сброс `F-1` с `Mavic 3T` с `70 м` (воздушный подрыв!), сброс `VOG-17` и `HEDP`, пехотный бросок `M67`/`F-1` с анимацией чеки и скобы.

- [ ] **Step 5: Commit**
  `git add client && git commit -m "feat(audio): add wave-retarded Doppler UAV acoustics and complete UAV/grenade SFX pack"`
