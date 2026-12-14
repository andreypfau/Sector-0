# Состояние мира при входе и смене измерения

## Проверка до правок · bb9ac36

Сопоставлены варианты из `crates/sector0_protocol/src/messages.rs` и списки `permits` в `client/src/main/java/com/sector0/client/protocol/Sector0Messages.java`. По именам различий нет. Равенство имён не доказывает побайтную совместимость. Фреймы `sector0:v1` имеют префикс версии 2 в big endian. Rust `codec.rs`, `limits.rs` и Java `Sector0Codec.java`, `Sector0Limits.java` ограничивают вход на сервер 32 767 байтами и вход на клиент 262 144 байтами.

### Клиент отправляет 40 сообщений

- `VehicleInput`, `SeatAction`, `LrfPing`, `SmokeDeploy`, `FireExtinguisher`, `DeployToggle`
- `IndirectAimRequest`, `IndirectFireOrder`, `ManualQuadrantInput`, `SpotTargetRequest`, `MapTilesRequest`, `UavLauncherInteract`
- `UavLaunchOrder`, `UavCommand`, `ThrowGrenade`, `UavEquipmentAction`, `FpvControlInput`, `UavGimbalControl`
- `UavPayloadDrop`, `UavCameraSwitch`, `RadioDeviceControl`, `RadioPttState`, `EwJammerConfig`, `EwJammerMountAction`
- `RadioUdpAuthRequest`, `StrategicViewCenter`, `MedicalSessionRequest`, `MedicalHold`, `MedicalActionCommit`, `ProvisionConsumeAction`
- `MedicalInspectQuery`, `MedicalRespawnRequest`, `WeaponFireRequest`, `WeaponActionRequest`, `WeaponAttachSwapRequest`, `MagPackAction`
- `PlayerStanceRequest`, `WeaponObstructionSync`, `PlayerMovementEvent`, `GearActionRequest`

### Сервер отправляет 62 сообщения

- `VehicleSpawn`, `VehicleDespawn`, `VehicleState`, `ProjectileSpawn`, `ProjectileImpact`, `XRayHit`
- `TurretDetach`, `SmokeCloud`, `BlockDecalBatch`, `MedicalState`, `PlayerFallCue`, `PlayerImpactCue`
- `CorpseRagdoll`, `SeatOccupancy`, `RagdollNpcBatch`, `RagdollNpcDespawn`, `VehicleHitDecal`, `VehicleCue`
- `IndirectSolution`, `TacticalMapSnapshot`, `ProjectileUpdateBatch`, `BackblastEvent`, `SpotFeedback`, `MapTileChunk`
- `UavLauncherState`, `UavSpawn`, `UavStateBatch`, `UavDespawn`, `BlastWaveEvent`, `GrenadeEvent`
- `UavDropProjectile`, `FpvLinkTelemetry`, `FuelFirePatchSync`, `FiberFilamentSync`, `RadioUdpSession`, `RadioStateSync`
- `RadioSpectrumSnapshot`, `RadioScanResult`, `EwJammerRadioSync`, `PeerUavVisualSync`, `BenchSnapshot`, `MedicalDetailedState`
- `MedicalInspectSnapshot`, `MedicalSessionAck`, `MedicalHoldSync`, `PeerMedicalVisualSync`, `CorpsePostMortemUpdate`, `WeaponStateSync`
- `WeaponShotBroadcast`, `WeaponBulletImpact`, `WeaponBulletBounce`, `MagPackSessionSync`, `PlayerStanceSync`, `PlayerWeaponVisualSync`
- `WeaponHitFeedback`, `PlayerStaminaSync`, `PlayerBodyAnimSync`, `PlayerVocalEvent`, `PlayerCombatFlinch`, `PlayerGearSync`
- `BackpackContentsSync`, `ArmorImpactEvent`

## Что можно использовать повторно

- Код 0x08 обозначает появление `SmokeCloud`. Оба кодека передают два u32, три f64 координат, три f32 скорости, радиус и длительность f32 и флаг. Повторять его как исправление нельзя. Текущий Rust отбрасывает уже известный ID, Java перезапускает возраст. В момент позднего входа одноразовое событие уже прошло.
- `BlockDecalBatch` хранит положение блока, грань и вид. Для следа отсутствуют положение на доле грани, поворот, сторона стопы, время жизни и идентификатор. `PlayerBodyAnimSync`, `PlayerStanceSync` и стандартные перемещения позволяют восстановить движение, но не историю контактов.
- `FuelFirePatchSync`, `GrenadeEvent` и `BlastWaveEvent` относятся к отдельным объектам и событиям. Ни один из них не является полным снимком облаков. Уже подтверждённые сервером эффекты можно использовать как вход анимации, не добавляя клиентских команд.
- `PlayerSpawnInfo` в закреплённой ревизии mcrs 0a84dab и `CurrentDimension` сообщают ключ измерения, но не общее начальное значение для окраски. Для разных миров ключ верхнего мира одинаков. Игроку достаточно производного значения декора. Исходный seed не передаётся.
- Лечение уже имеет `MedicalHold`, `MedicalHoldSync`, `PeerMedicalVisualSync` и дополнительный `sector0:aid_pose_v1`. В `medical_plugin.rs` обработчик `MedicalActionCommit` пуст. Старое сообщение остаётся читаемым только ради совместимости. Нужно отдельно проверять невозможность мгновенного применения.

## Совместимость окружения

Новый канал `sector0:environment_v1` использует отдельную подписку по образцу `sector0:aid_pose_v1`. Версия и байты `sector0:v1` остаются прежними. Старый клиент получает только прежние события. На старом сервере новый клиент сохраняет прежнюю отрисовку, пока не придёт первый корректный снимок. Повторное подключение и смена измерения сбрасывают временное состояние. Сервер выбирает владельца по соединению. Клиент может передать только номер подписки, без ID игрока, позиции, плотности и игровых действий.

Снимок целиком заменяет состояние облаков. Пустой список очищает его. Возраст не перезапускается, повтор звука и частиц появления исключён. Принимаются только снимки текущей подписки и с более новым порядковым номером с учётом переполнения u32. Отклонять повтор облака в списке, неизвестный формат, неверную длину, лишние байты, недопустимые числа и превышение лимита до изменения видимого состояния.

## Байты версии 1

| Часть | Типы в порядке записи | Размер |
| --- | --- | --- |
| Подписка | u8 версии, ненулевой u32 поколения | 5 |
| Заголовок снимка | подписка, u32 номера, u32 декора, u8 количества | 14 |
| Облако | тело 0x08 без префикса, u16 возраста в тиках, u8 режима | 56 |
| Режим 0 | весь объём имеет множитель 255 | 0 |
| Режим 1 | множители u8 для 8×8×8 ячеек, первым меняется x, затем y и z | 512 |

Все числа big endian. Не более 48 облаков и 27 278 байт. Координаты и скорость берутся на момент снимка, длительность полная. Радиус больше нуля и не больше 64 блоков, длительность до 300 с и больше возраста. Размеры и возраст проверяют оба декодера. Единый образец в `crates/sector0_protocol/tests/fixtures/environment-v1.hex` сохраняет старое тело события побайтно.

Проверка 14 декабря в рабочей копии. Все 36 тестов `sector0_protocol`, Clippy с запретом предупреждений и 29 тестов пакета Java `com.sector0.client.protocol` прошли. Проверка кодеков не покрывает доставку в игре.

## Следы на снегу · проверка до правок 788f90d

Предыдущие 102 вида сообщений по-прежнему доступны. `BlockDecalBatch` не кодирует сторону, ориентацию, высоту опоры и срок жизни. В проверке №47 на 22 блоках получились 52 следа у игрока и 27 у наблюдателя. Отображать второй экземпляр своей модели как наблюдаемого игрока нельзя. До подтверждения от сервера используется местный расчёт без дубля.

Предусмотрена отдельная добровольная подписка `sector0:footprints_v1` с теми же пятью байтами запроса, что у окружения. Она не включает клиентов автоматически. Снимок при входе относится только к видимым поблизости следам. Дальше передаются изменения. Поток надёжный и упорядоченный. Удаление опоры, выход из области и истечение времени удаляют отпечаток. Полная замена при смене поколения очищает старый след. Невалидный пакет отклоняется целиком. В пакетах нет имени или идентификатора игрока.

Версия 1, big endian. После пятибайтового заголовка идут `sequence:u32`, `clock:u32`, флаг полной замены, два списка с длинами в формате общего кодека. Добавление содержит `id:u32`, `pos:f64[3]`, `yaw:f32` в радианах от +Z к +X, высоту блока опоры `ground_y:i32`, байт признаков (бит 0 для правой стопы, бит 1 для неполной формы), `born:u32`. Удаление содержит только ID. Оба списка ограничены 512 элементами. ID уникальны во всём сообщении. Пример для обоих языков хранится в `crates/sector0_protocol/tests/fixtures/trail-v1.hex`.

Сервер отбирает отпечатки в радиусе 80 блоков. Время циклическое, в сухую погоду единица соответствует 25 мс. Срок жизни 1800 единиц, или 45 с на сухом снегу и 10 с при непрерывных осадках. При изменениях кадр передаётся сразу. Для затухания все наблюдатели получают общие отметки времени. Клиент не удаляет такой след по собственному FPS или видимости снега в своей камере. В Java добавлены только кодек и проверка байтов. Проверка отображения проведена на Rust.
