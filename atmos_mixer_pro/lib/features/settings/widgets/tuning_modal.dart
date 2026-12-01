import 'dart:math' as math;
import 'dart:async';
import 'dart:convert';
import 'dart:ui' as ui;
import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:shared_preferences/shared_preferences.dart';
import '../../../core/theme/colors.dart';
import '../../../core/state/global_state.dart';
import '../../../core/utils/channel_routing.dart';
import '../../../src/rust/api/simple.dart';
import '../../../src/rust/common/config.dart';
import '../../exhibition/state/position_eq.dart';
import 'eq_cut_math.dart';

class ChannelTuningState {
  final double delay;
  final bool phaseInvert;
  final double gainDb;
  final List<bool> bandEnabled;
  /// 해당 밴드를 스피커 배치 자동 계산이 소유하는가.
  ///
  /// true면 `acousticSyncProvider`가 스피커를 움직일 때마다 덮어쓴다.
  /// 엔지니어가 그 밴드를 UI에서 건드리는 순간 false로 풀려(수동 전환)
  /// 더 이상 자동 계산이 손대지 않는다. `position_eq.dart` 참고.
  final List<bool> bandAuto;
  /// 채널 게인을 스피커 배치 자동 계산이 소유하는가.
  /// 엔지니어가 게인을 직접 만지면 false가 되어 자동 계산이 손을 뗀다.
  final bool gainAuto;
  /// 채널 딜레이를 자동 계산이 소유하는가. [gainAuto]와 같은 규칙.
  final bool delayAuto;
  final List<EqType> bandTypes;
  final List<int> bandSlopes;
  final List<double> freqs;
  final List<double> gains;
  final List<double> qs;
  final bool isStereoLinked;
  
  // ⭐️ 튜닝 완료 후 3D 룸 조작에 의한 덮어쓰기 방지용 잠금 장치
  final bool isTuningLocked;

  ChannelTuningState({
    required this.delay,
    required this.phaseInvert,
    required this.gainDb,
    required this.bandEnabled,
    List<bool>? bandAuto,
    this.gainAuto = true,
    this.delayAuto = true,
    required this.bandTypes,
    List<int>? bandSlopes,
    required this.freqs,
    required this.gains,
    required this.qs,
    required this.isStereoLinked,
    this.isTuningLocked = false,
  })  : bandAuto = bandAuto ?? defaultBandAuto(),
        bandSlopes = (bandSlopes ?? List.filled(8, 12))
            .map(sanitizeSlope)
            .toList();

  /// 슬로프를 EQ 화면 드롭다운이 가진 값(12/18/24) 중 가장 가까운 것으로 맞춘다.
  ///
  /// 드롭다운은 목록에 없는 값을 받으면 assertion으로 화면 전체를 죽인다.
  /// 이전 빌드가 48을 저장해 둔 상태도 불러올 때 여기서 정리된다.
  static int sanitizeSlope(int slope) {
    const allowed = [12, 18, 24];
    var best = allowed.first;
    for (final a in allowed) {
      if ((a - slope).abs() < (best - slope).abs()) best = a;
    }
    return best;
  }

  /// 자동 슬롯(0~4)은 기본으로 무장, 뒤의 3개는 처음부터 엔지니어 몫이다.
  static List<bool> defaultBandAuto() =>
      List.generate(8, (i) => i < kAutoEqSlotCount);

  factory ChannelTuningState.initial() {
    return ChannelTuningState(
      delay: 0.0,
      phaseInvert: false,
      gainDb: 0.0,
      bandEnabled: List.filled(8, false),
      bandAuto: defaultBandAuto(),
      bandTypes: List.filled(8, EqType.bell),
      bandSlopes: List.filled(8, 12),
      freqs: List.generate(
        8,
        (i) => math.min(100 * math.pow(2, i), 20000.0).toDouble(),
      ),
      gains: List.filled(8, 0.0),
      qs: List.filled(8, 0.707),
      // 기본값은 해제다. 예전에는 true였는데, 짝 채널(1<->2)에
      // 전체 튜닝을 통째로 복사하는 경로가 있어서 모노 스피커 2대를
      // 쓰면 Mono-2를 저장할 때마다 Mono-1이 통째로 덮어써졌다.
      // 스테레오 페어는 사용자가 명시적으로 켜는 기능이어야 한다.
      isStereoLinked: false,
      isTuningLocked: false,
    );
  }

  ChannelTuningState copyWith({
    double? delay,
    bool? phaseInvert,
    double? gainDb,
    List<bool>? bandEnabled,
    List<bool>? bandAuto,
    bool? gainAuto,
    bool? delayAuto,
    List<EqType>? bandTypes,
    List<int>? bandSlopes,
    List<double>? freqs,
    List<double>? gains,
    List<double>? qs,
    bool? isStereoLinked,
    bool? isTuningLocked,
  }) {
    return ChannelTuningState(
      delay: delay ?? this.delay,
      phaseInvert: phaseInvert ?? this.phaseInvert,
      gainDb: gainDb ?? this.gainDb,
      bandEnabled: bandEnabled ?? this.bandEnabled,
      bandAuto: bandAuto ?? this.bandAuto,
      gainAuto: gainAuto ?? this.gainAuto,
      delayAuto: delayAuto ?? this.delayAuto,
      bandTypes: bandTypes ?? this.bandTypes,
      bandSlopes: bandSlopes ?? this.bandSlopes,
      freqs: freqs ?? this.freqs,
      gains: gains ?? this.gains,
      qs: qs ?? this.qs,
      isStereoLinked: isStereoLinked ?? this.isStereoLinked,
      isTuningLocked: isTuningLocked ?? this.isTuningLocked,
    );
  }

  Map<String, dynamic> toJson() {
    return {
      'delay': delay,
      'phaseInvert': phaseInvert,
      'gainDb': gainDb,
      'bandEnabled': bandEnabled,
      'bandAuto': bandAuto,
      'gainAuto': gainAuto,
      'delayAuto': delayAuto,
      'bandTypes': bandTypes.map((e) => e.index).toList(),
      'bandSlopes': bandSlopes,
      'freqs': freqs,
      'gains': gains,
      'qs': qs,
      'isStereoLinked': isStereoLinked,
      'isTuningLocked': isTuningLocked,
    };
  }

  factory ChannelTuningState.fromJson(Map<String, dynamic> json) {
    return ChannelTuningState(
      delay: (json['delay'] as num?)?.toDouble() ?? 0.0,
      phaseInvert: (json['phaseInvert'] as bool?) ?? false,
      gainDb: (json['gainDb'] as num?)?.toDouble() ?? 0.0,
      // 예전 저장본의 'reverbSend' 키는 읽지 않는다. 채널 리버브 센드는
      // 스피커 인스펙터(SpeakerNode.reverbSend) 한 곳에서만 관리한다.
      bandEnabled: json['bandEnabled'] != null
          ? (json['bandEnabled'] as List).cast<bool>()
          : List.filled(8, false),
      // 키가 없는 예전 저장본은 자동 슬롯을 무장한 상태로 올린다.
      // 이 기능이 생기기 전 상태라 수동으로 지켜야 할 밴드가 없다.
      bandAuto: json['bandAuto'] != null
          ? (json['bandAuto'] as List).cast<bool>()
          : defaultBandAuto(),
      gainAuto: (json['gainAuto'] as bool?) ?? true,
      delayAuto: (json['delayAuto'] as bool?) ?? true,
      bandTypes: json['bandTypes'] != null
          ? (json['bandTypes'] as List)
              .map((e) => EqType.values[e as int])
              .toList()
          : List.filled(8, EqType.bell),
      bandSlopes: json['bandSlopes'] != null
          ? (json['bandSlopes'] as List).map((e) => (e as num).toInt()).toList()
          : List.filled(8, 12),
      freqs: json['freqs'] != null
          ? (json['freqs'] as List).map((e) => (e as num).toDouble()).toList()
          : List.generate(
              8,
              (i) => math.min(100 * math.pow(2, i), 20000.0).toDouble(),
            ),
      gains: json['gains'] != null
          ? (json['gains'] as List).map((e) => (e as num).toDouble()).toList()
          : List.filled(8, 0.0),
      qs: json['qs'] != null
          ? (json['qs'] as List).map((e) => (e as num).toDouble()).toList()
          : List.filled(8, 0.707),
      isStereoLinked: (json['isStereoLinked'] as bool?) ?? true,
      isTuningLocked: (json['isTuningLocked'] as bool?) ?? false,
    );
  }
}

class TuningStateNotifier extends Notifier<Map<int, ChannelTuningState>>
    with WidgetsBindingObserver {
  bool _isLoaded = false;
  Timer? _saveTimer;

  @override
  Map<int, ChannelTuningState> build() {
    try {
      WidgetsBinding.instance.addObserver(this);
      ref.onDispose(() {
        try {
          WidgetsBinding.instance.removeObserver(this);
        } catch (_) {}
        _saveTimer?.cancel();
      });
    } catch (_) {
      ref.onDispose(() {
        _saveTimer?.cancel();
      });
    }
    Future.microtask(ensureLoaded);
    return {};
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.paused ||
        state == AppLifecycleState.inactive) {
      if (_saveTimer != null && _saveTimer!.isActive) {
        _saveTimer!.cancel();
        _saveToPrefs();
      }
    }
  }

  /// 저장된 튜닝을 한 번만 불러온다. 여러 곳에서 동시에 불러도 같은 불러오기를 기다린다
  /// (자동 계산은 이걸 기다린 뒤에 계산한다 — acoustic_sync_provider.dart).
  Future<void> ensureLoaded() {
    if (_isLoaded) return Future.value();
    return _loading ??= _load().then((_) => _isLoaded = true);
  }

  Future<void>? _loading;

  /// 프로젝트 파일을 불러온 뒤 저장소를 다시 읽는다(core/state/project_file.dart).
  /// 이미 불러온 상태여도 새 파일의 값으로 덮어써야 하므로 그냥 다시 읽는다.
  Future<void> reloadFromPrefs() async {
    await _load(resetWhenAbsent: true);
    _isLoaded = true;
  }

  /// 저장 스키마 버전. 올리면 아래 마이그레이션이 한 번 돈다.
  static const int _schemaVersion = 4;
  static const String _schemaVersionKey = 'tuning_state_schema_version';

  /// [resetWhenAbsent]는 프로젝트 전환에서만 켠다. 앱 시작 경로에서 켜면, 저장값이
  /// 아직 없는 상태에서 자동 계산(acoustic_sync)이 방금 채워 넣은 값을 지워버린다.
  Future<void> _load({bool resetWhenAbsent = false}) async {
    final prefs = await SharedPreferences.getInstance();
    final storedVersion = prefs.getInt(_schemaVersionKey) ?? 1;
    // v1에서는 EQ 화면이 로드 전에 저장을 실행해 8밴드를 전부
    // Bell/1000Hz/off로 덮어쓰고, 그 변경을 "사람이 고쳤다"로 오인해
    // bandAuto/gainAuto/delayAuto를 모두 내려버리는 버그가 있었다.
    // 그 상태로 저장된 플래그는 신뢰할 수 없으므로 한 번 되살린다.
    // v2 마이그레이션은 이미 한 번 돌았지만, 그 시점에는 syncFromBackendConfig가
    // 앱을 켤 때마다 플래그를 도로 꺼뜨리는 버그가 남아 있어서 곧바로 다시
    // 오염됐다. 그 원인을 고쳤으니 한 번 더 되살린다.
    // v4: "잠그지 않으면 자동 계산이 항상 반영된다"로 규칙이 바뀌었다. 예전
    // 규칙에서 수동으로 고정돼 저장된 밴드들을 한 번 풀어준다.
    final needsAutoFlagReset = storedVersion < 4;
    final jsonString = prefs.getString('tuning_state');
    if (jsonString == null && resetWhenAbsent) {
      // 다른 프로젝트를 불러왔을 때 이전 프로젝트의 채널 튜닝이 남지 않게 한다
      // (core/state/project_file.dart).
      state = {};
      applyAllToBackend();
    }
    if (jsonString != null) {
      try {
        final decoded = jsonDecode(jsonString) as Map<String, dynamic>;
        final Map<int, ChannelTuningState> loadedState = {};
        for (final entry in decoded.entries) {
          loadedState[int.parse(entry.key)] = ChannelTuningState.fromJson(
            entry.value as Map<String, dynamic>,
          );
        }
        state = needsAutoFlagReset
            ? loadedState.map((k, v) => MapEntry(
                  k,
                  v.copyWith(
                    bandAuto: ChannelTuningState.defaultBandAuto(),
                    gainAuto: true,
                    delayAuto: true,
                  ),
                ))
            : loadedState;

        applyAllToBackend();
      } catch (e) {
        debugPrint('Failed to load tuning state: $e');
      }
    }
    if (needsAutoFlagReset) {
      await prefs.setInt(_schemaVersionKey, _schemaVersion);
    }
  }

  void applyAllToBackend() {
    final tuningsToApply = <ChannelTuningParams>[];
    for (final entry in state.entries) {
      final channelKey = entry.key;
      final targetChannel = channelKey - 1;
      final tuning = entry.value;
      final bands = <EqBand>[];
      for (int i = 0; i < 8; i++) {
        bands.add(
          EqBand(
            enabled: tuning.bandEnabled[i],
            filterType: tuning.bandTypes[i],
            freq: tuning.freqs[i],
            gain: tuning.gains[i],
            qFactor: tuning.qs[i],
            slopeDbPerOct: tuning.bandSlopes[i],
          ),
        );
      }
      tuningsToApply.add(
        ChannelTuningParams(
          channel: targetChannel,
          delayMs: tuning.delay,
          eqBands: bands,
          phaseInvert: tuning.phaseInvert,
          gainDb: tuning.gainDb,
        ),
      );
    }
    // 엔진이 아직 기동 전이거나(FFI 미초기화) 장치 전환 중이면 이 호출이
    // 예외를 던진다. 그대로 두면 이 함수를 호출하는 쪽(음향 자동 동기화
    // 타이머 등)이 통째로 죽어 이후 재계산이 멈춘다. Dart 쪽 튜닝 상태는
    // 이미 갱신됐으므로, 전송만 건너뛰고 다음 변경 때 다시 시도한다.
    try {
      apiApplyAllChannelTunings(tunings: tuningsToApply);
    } catch (e) {
      debugPrint('채널 튜닝 전송 건너뜀(엔진 미준비): $e');
    }
  }

  /// 백엔드 `AppConfig`의 채널 설정을 튜닝 상태로 옮긴다.
  ///
  /// [treatAsManual]이 true면 불러온 EQ를 "엔지니어가 확정한 값"으로 보고
  /// 파일에 든 밴드를 수동으로 둔다(자동 계산이 덮어쓰지 않는다). 파일에 없는 밴드는 자동/수동 표시를 그대로 둔다. 사용자가 직접
  /// config 파일을 임포트한 경우가 그렇다. 단 지연·게인은 파일에 0이 아닌 값이 든 항목만 수동으로 두고, 0인 항목은
  /// 자동 계산에 맡긴 채로 둔다(보정값을 넣지 않은 채널이다).
  ///
  /// 기본값은 false다. 이 함수는 **앱을 켤 때마다** 자동으로도 불리는데
  /// (global_state.dart의 엔진 상태 스트림), 거기서도 수동으로 처리하면
  /// 켤 때마다 EQ 자동 계산이 영구히 꺼져서 스피커를 움직여도 EQ가 절대
  /// 갱신되지 않는다. 실기 계측에서 `bandAuto=[false×5]`인데
  /// `gainAuto/delayAuto=true`인 조합이 잡혔고, 그 출처가 여기였다.
  void syncFromBackendConfig(AppConfig config, {bool treatAsManual = false}) {
    final Map<int, ChannelTuningState> newState = {};

    void processConfigs(Map<int, ChannelSetting> configs) {
      for (final entry in configs.entries) {
        final chKey = entry.key;
        final setting = entry.value;

        // 이미 들고 있는 상태가 있으면 그걸 기준으로 시작한다.
        //
        // 예전에는 늘 `List.filled(8, 1000.0)`에서 출발해 상태를 통째로
        // 교체했다. config.json에 해당 채널의 eqBands가 없거나 비어 있으면
        // 8밴드가 전부 bell/1000Hz/꺼짐이 되는데, 이 함수는 엔진이 config를
        // 브로드캐스트할 때마다 불린다. 그래서 스피커 배치로 방금 계산한
        // EQ가 곧바로 지워졌다(실기 계측: 정상값 -> 직후 1000Hz로 덮임).
        final existing = state[chKey];
        final bandEnabled = List<bool>.from(
            existing?.bandEnabled ?? List.filled(8, false));
        final bandTypes = List<EqType>.from(
            existing?.bandTypes ?? List.filled(8, EqType.bell));
        final freqs = List<double>.from(existing?.freqs ??
            List.generate(
                8, (i) => math.min(100 * math.pow(2, i), 20000.0).toDouble()));
        final gains = List<double>.from(existing?.gains ?? List.filled(8, 0.0));
        final qs = List<double>.from(existing?.qs ?? List.filled(8, 0.707));
        final bandSlopes =
            List<int>.from(existing?.bandSlopes ?? List.filled(8, 12));

        // config에 실제 밴드가 들어 있을 때만 그 값으로 덮는다.
        for (int i = 0; i < setting.eqBands.length && i < 8; i++) {
          final band = setting.eqBands[i];
          bandEnabled[i] = band.enabled;
          bandTypes[i] = band.filterType;
          freqs[i] = band.freq;
          gains[i] = band.gain;
          qs[i] = band.qFactor;
          bandSlopes[i] = ChannelTuningState.sanitizeSlope(band.slopeDbPerOct);
        }

        newState[chKey] = ChannelTuningState(
          // 딜레이/게인/위상도 자동 계산이 소유 중이면 config 값으로
          // 되돌리지 않는다.
          delay: (existing != null && existing.delayAuto)
              ? existing.delay
              : setting.delayMs,
          phaseInvert:
              existing?.phaseInvert ?? setting.phaseInvert,
          gainDb: (existing != null && existing.gainAuto)
              ? existing.gainDb
              : setting.gainDb,
          bandEnabled: bandEnabled,
          // 자동/수동 플래그는 config.json에 없다. 이미 들고 있던 값이 있으면
          // 그대로 유지하고(엔지니어가 떼어놓은 밴드를 지키기 위해),
          // 없으면 자동 계산이 소유하도록 무장한 채로 시작한다.
          // 확정값으로 불러올 때도 파일에 든 밴드만 수동으로 지킨다. 파일에 없는 밴드는 이 PC의 값과 자동/수동 표시를
          // 그대로 둔다(2026-11-25 Windows 실기: EQ 밴드가 없는 프로젝트를 불러오자 CH1~3의 bandAuto 8개가 모두 false).
          bandAuto: treatAsManual
              ? List.generate(8, (i) {
                  if (i < setting.eqBands.length) return false;
                  final kept = existing?.bandAuto;
                  return (kept != null && i < kept.length) ? kept[i] : ChannelTuningState.defaultBandAuto()[i];
                })
              : (state[chKey]?.bandAuto ?? ChannelTuningState.defaultBandAuto()),
          // 확정값으로 불러올 때도 파일에 손 보정값(0이 아님)이 든 항목만 수동으로 지킨다. 0은 보정값을 넣지 않은
          // 채널이라, 그것까지 수동으로 굳히면 스피커를 놓아도 그 채널의 자동 게인·지연이 영영 계산되지 않는다
          // (2026-11-24 Windows 실기: 스피커 배치 없는 프로젝트를 불러오자 CH1~3의 gainAuto/delayAuto가 false).
          gainAuto: treatAsManual ? setting.gainDb == 0.0 : (state[chKey]?.gainAuto ?? true),
          delayAuto: treatAsManual ? setting.delayMs == 0.0 : (state[chKey]?.delayAuto ?? true),
          bandTypes: bandTypes,
          bandSlopes: bandSlopes,
          freqs: freqs,
          gains: gains,
          qs: qs,
          // 링크는 튜닝 창의 사용자 스위치다 — 이미 있으면 그대로 둔다. 처음 보는 채널만 스테레오 줄이 있으면 링크된
          // 채로 시작한다(예전에는 동기화할 때마다 줄 종류로 다시 정해, 끈 링크가 앱을 켤 때마다 다시 켜졌다).
          isStereoLinked:
              existing?.isStereoLinked ?? config.stereoConfigs.containsKey(chKey),
          // 튜닝 잠금도 사용자 스위치다 — config.json에 없으므로 들고 있던 값을 지킨다. 예전에는 빠져 있어 동기화(앱 시작·
          // 설정 변경 때마다)가 잠금을 풀었고, 풀린 채널을 자동 계산이 덮어 EQ·게인이 되돌아갔다(2026-12-01 현장).
          isTuningLocked: existing?.isTuningLocked ?? false,
        );
      }
    }

    // 채널 보정값은 그 채널의 모노 줄 값이 이긴다: 멀티 → 스테레오 → 모노 순서로 모노가 마지막에 남는다(엔진
    // AudioMixer::new·api_get_config와 같다). 예전에는 모노가 먼저라, 출력 설정에서 새로 켠 스테레오·멀티 줄의
    // 기본값(지연 0·게인 0)이 수동 보정값을 덮었다(2026-11-22). 모노 줄이 없는 채널은 스테레오·멀티 값을 쓴다.
    processConfigs(config.multiConfigs);
    processConfigs(config.stereoConfigs);
    processConfigs(config.monoConfigs);

    // config에 없는 채널의 상태까지 날리지 않는다.
    state = {...state, ...newState};
    if (!_isLoaded) {
      // 저장된 튜닝을 아직 불러오지 않았다(앱 시작 때 로딩 화면이 config를 먼저 읽는다). 지금 저장하면
      // 방금 채운 기본값이 저장값을 덮고 이어지는 불러오기가 그 기본값을 읽어, 스피커가 없는 채널의
      // 튜닝이 사라진다(2026-11-01 Windows 실기: CH2 -4.5dB -> 0dB). 불러온 값 위에서 다시 맞춘다.
      ensureLoaded().then((_) {
        if (ref.mounted) {
          syncFromBackendConfig(config, treatAsManual: treatAsManual);
        }
      }, onError: (Object e) => debugPrint('채널 튜닝 불러오기 실패, config 동기화 건너뜀: $e'));
      return;
    }
    _saveToPrefs();
  }

  ChannelTuningState getTuning(int channel) {
    return state[channel] ?? ChannelTuningState.initial();
  }

  /// 사용자(EQ UI)가 부르는 저장 경로.
  ///
  /// 자동 슬롯이라도 사람이 값을 바꿨으면 그 밴드를 수동으로 풀어준다.
  /// 그래야 다음에 스피커를 움직였을 때 엔지니어가 고쳐놓은 값이 자동 계산에
  /// 다시 덮이지 않는다. 위젯마다 플래그를 끄는 코드를 넣는 대신 저장 경로
  /// 한 곳에서 처리한다.
  void saveTuning(int channel, ChannelTuningState tuning) {
    // 잠그지 않은 채널은 자동 계산이 항상 이긴다.
    //
    // 예전에는 사람이 값을 바꾸면 그 밴드를 자동에서 떼어냈다. 그런데 EQ를
    // 초기화하거나 잠깐 손만 대도 그 밴드가 영구히 수동으로 고정돼, 스피커를
    // 옮겨도 다시 계산되지 않았다. 수동으로 지키고 싶으면 Lock Tuning을 쓴다
    // (음향 자동 동기화가 잠근 채널을 통째로 건너뛴다).
    state = {...state, channel: tuning};
    _saveTimer?.cancel();
    _saveTimer = Timer(const Duration(milliseconds: 500), _saveToPrefs);
    applyAllToBackend();
  }

  /// 자동 계산(`acousticSyncProvider`)이 부르는 저장 경로.
  ///
  /// [base]는 딜레이·게인·위상까지 이미 반영된 튜닝이고, [autoBands]는
  /// `computeAutoEqBands`의 결과다. EQ는 무장된 슬롯만 덮어쓴다.
  ///
  /// `saveTuning`과 달리 자동 해제(disarm)를 하지 않는다 — 자동 계산 자신이
  /// 쓴 값을 사람이 손댄 것으로 오해하면 안 되기 때문이다.
  ///
  /// 저장된 값과 정말로 달라진 게 하나도 없으면 false를 돌려줘서, 호출자가
  /// 불필요한 백엔드 커맨드로 오디오 스레드를 깨우지 않게 한다.
  bool applyAutoTuning(
    int channel,
    ChannelTuningState base,
    List<AutoEqBand> autoBands,
  ) {
    final stored = state[channel];
    final bandEnabled = List<bool>.from(base.bandEnabled);
    final bandTypes = List<EqType>.from(base.bandTypes);
    final bandSlopes = List<int>.from(base.bandSlopes);
    final freqs = List<double>.from(base.freqs);
    final gains = List<double>.from(base.gains);
    final qs = List<double>.from(base.qs);

    bool changed = false;
    for (final band in autoBands) {
      final i = band.slot;
      if (i < 0 || i >= 8) continue;
      if (!base.bandAuto[i]) continue; // 엔지니어가 가져간 밴드
      if (bandEnabled[i] != band.enabled ||
          bandTypes[i] != band.type ||
          bandSlopes[i] != band.slopeDbPerOct ||
          freqs[i] != band.freq ||
          gains[i] != band.gain ||
          qs[i] != band.q) {
        changed = true;
      }
      bandEnabled[i] = band.enabled;
      bandTypes[i] = band.type;
      bandSlopes[i] = band.slopeDbPerOct;
      freqs[i] = band.freq;
      gains[i] = band.gain;
      qs[i] = band.q;
    }

    // 엔지니어가 직접 만진 게인/딜레이는 되돌리지 않는다.
    final prevDelay = stored?.delay ?? base.delay;
    final prevGain = stored?.gainDb ?? base.gainDb;
    final merged = base.copyWith(
      delay: base.delayAuto ? base.delay : prevDelay,
      gainDb: base.gainAuto ? base.gainDb : prevGain,
      bandEnabled: bandEnabled,
      bandTypes: bandTypes,
      bandSlopes: bandSlopes,
      freqs: freqs,
      gains: gains,
      qs: qs,
    );

    // EQ 외 항목(딜레이·게인·위상)도 변화 판정에 포함한다.
    if (stored != null &&
        (stored.delay != merged.delay ||
            stored.gainDb != merged.gainDb ||
            stored.phaseInvert != merged.phaseInvert)) {
      changed = true;
    }
    if (stored == null) changed = true;
    if (!changed) return false;

    state = {...state, channel: merged};
    _saveTimer?.cancel();
    _saveTimer = Timer(const Duration(milliseconds: 500), _saveToPrefs);
    return true;
  }

  /// 게인/딜레이를 다시 자동 계산에 맡긴다.
  void rearmAutoValue(int channel, {required bool gain}) {
    final tuning = state[channel];
    if (tuning == null) return;
    state = {
      ...state,
      channel: gain
          ? tuning.copyWith(gainAuto: true)
          : tuning.copyWith(delayAuto: true),
    };
    _saveTimer?.cancel();
    _saveTimer = Timer(const Duration(milliseconds: 500), _saveToPrefs);
  }

  /// 밴드를 다시 자동 계산에 맡긴다(EQ UI의 "Re-arm Auto"용).
  void rearmAutoBand(int channel, int bandIndex) {
    final tuning = state[channel];
    if (tuning == null || bandIndex < 0 || bandIndex >= kAutoEqSlotCount) return;
    final next = List<bool>.from(tuning.bandAuto);
    next[bandIndex] = true;
    state = {...state, channel: tuning.copyWith(bandAuto: next)};
    _saveTimer?.cancel();
    _saveTimer = Timer(const Duration(milliseconds: 500), _saveToPrefs);
  }

  Future<void> _saveToPrefs() async {
    final prefs = await SharedPreferences.getInstance();
    final mapToSave = state.map(
      (key, value) => MapEntry(key.toString(), value.toJson()),
    );
    await prefs.setString('tuning_state', jsonEncode(mapToSave));
  }
}

final tuningStateProvider =
    NotifierProvider<TuningStateNotifier, Map<int, ChannelTuningState>>(
      TuningStateNotifier.new,
    );

class TuningModal extends ConsumerStatefulWidget {
  const TuningModal({super.key});

  @override
  ConsumerState<TuningModal> createState() => _TuningModalState();
}

class _TuningModalState extends ConsumerState<TuningModal>
    with SingleTickerProviderStateMixin {
  int _selectedChannel = 1;
  bool _isStereoLinked = true;
  bool _isTuningLocked = false;
  bool _phaseInvert = false;
  final TextEditingController _delayController = TextEditingController(
    text: '0.0',
  );
  final TextEditingController _gainController = TextEditingController(
    text: '0.0',
  );

  /// 스테퍼 입력 필드별 포커스 노드. 사용자가 타이핑 중인 필드를 provider 상태로
  /// 되쓰지 않기 위해 사용한다(_safeSetText 참고).
  final Map<TextEditingController, FocusNode> _stepperFocusNodes = {};

  FocusNode _focusNodeFor(TextEditingController controller) =>
      _stepperFocusNodes.putIfAbsent(controller, FocusNode.new);

  int _activeBandIndex = 0;
  int _hoverIndex = -1;
  bool _isDragging = false;
  Offset _dragStartPos = Offset.zero;
  double _dragStartGain = 0.0;

  // 8 bands state
  final List<bool> _bandEnabled = List.filled(8, false);
  final List<EqType> _bandTypes = List.filled(8, EqType.bell);
  final List<int> _bandSlopes = List.filled(8, 12);
  final List<TextEditingController> _freqControllers = [];
  final List<TextEditingController> _gainControllers = [];
  final List<TextEditingController> _qControllers = [];

  Timer? _throttleTimer;

  static const double minFreq = 20.0;
  static const double maxFreq = 20000.0;
  static const double minGain = -30.0;
  static const double maxGain = 30.0;

  // Variable Y-Axis Display Range & Auto Scale
  bool _isAutoScale = true;
  double _currentMaxDb = 12.0;
  double _targetMaxDb = 12.0;
  late AnimationController _scaleController;
  late Animation<double> _scaleAnimation;

  @override
  void initState() {
    super.initState();
    _scaleController = AnimationController(
      vsync: this,
      duration: const Duration(milliseconds: 200),
    );
    _scaleAnimation =
        Tween<double>(begin: 12.0, end: 12.0).animate(_scaleController);
    _scaleController.addListener(() {
      setState(() {
        _currentMaxDb = _scaleAnimation.value;
      });
    });

    for (int i = 0; i < 8; i++) {
      _freqControllers.add(TextEditingController());
      _gainControllers.add(TextEditingController());
      _qControllers.add(TextEditingController());
    }

    // We delay the load so we don't modify provider state during init.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      _loadStateForChannel(_selectedChannel);
      _updateAutoScale(force: true);
    });
  }

  /// 자동 스케일 모드일 때만 Y축 표시 범위를 다시 계산한다.
  ///
  /// `force`는 "값이 안 바뀌었어도 다시 적용하라"는 뜻이지, "수동 설정을
  /// 무시하라"는 뜻이 아니다. 예전에는 `!_isAutoScale && !force`로 묶여 있어
  /// force가 붙은 호출(_loadStateForChannel 등)이 사용자가 30dB로 고정해둔
  /// 설정을 덮어썼다. 채널 튜닝이 바뀔 때마다 _loadStateForChannel이 불리므로
  /// (스피커 위치 기반 FX 자동 동기화가 켜진 뒤로는 더 자주) 수동 범위가
  /// 계속 풀렸다. 수동 모드면 어떤 경우에도 건드리지 않는다.
  void _updateAutoScale({bool force = false}) {
    if (!_isAutoScale) return;

    double maxAbsGain = 0.0;
    for (int i = 0; i < 8; i++) {
      final double g = (double.tryParse(_gainControllers[i].text) ?? 0.0).abs();
      if (_bandEnabled[i] || i == _activeBandIndex) {
        if (g > maxAbsGain) maxAbsGain = g;
      }
    }

    double newTarget;
    if (maxAbsGain > 12.0) {
      newTarget = 30.0;
    } else if (maxAbsGain > 6.0) {
      newTarget = 12.0;
    } else if (maxAbsGain > 3.0) {
      newTarget = 6.0;
    } else {
      newTarget = 3.0;
    }

    if ((newTarget - _targetMaxDb).abs() > 0.01 || force) {
      _targetMaxDb = newTarget;
      final beginVal = _currentMaxDb;
      _scaleAnimation = Tween<double>(
        begin: beginVal,
        end: newTarget,
      ).animate(CurvedAnimation(
        parent: _scaleController,
        curve: Curves.easeInOutCubic,
      ));
      _scaleController.forward(from: 0.0);
    }
  }

  void _setManualScale(double scale) {
    setState(() {
      _isAutoScale = false;
      _targetMaxDb = scale;
      final beginVal = _currentMaxDb;
      _scaleAnimation = Tween<double>(
        begin: beginVal,
        end: scale,
      ).animate(CurvedAnimation(
        parent: _scaleController,
        curve: Curves.easeInOutCubic,
      ));
      _scaleController.forward(from: 0.0);
    });
  }

  void _toggleAutoScale(bool auto) {
    setState(() {
      _isAutoScale = auto;
      if (auto) {
        _updateAutoScale(force: true);
      }
    });
  }

  void _safeSetText(TextEditingController ctrl, String val) {
    // 사용자가 입력 중인 필드는 건드리지 않는다.
    // onChanged -> _saveCurrentState -> provider 갱신 -> ref.listen ->
    // _loadStateForChannel -> 여기 순으로 왕복하는데, 입력 중에 되쓰면
    // 타이핑한 글자가 지워지고 커서가 맨 앞으로 돌아간다.
    // 특히 '-'만 입력한 시점에는 파싱이 실패해 0.0으로 덮어써지므로
    // 음수 입력 자체가 불가능했다.
    final node = _stepperFocusNodes[ctrl];
    if (node != null && node.hasFocus) return;

    if (ctrl.text != val) {
      ctrl.text = val;
    }
  }

  void _loadStateForChannel(int channel) {
    final tuning = ref.read(tuningStateProvider.notifier).getTuning(channel);
    _stateLoaded = true;
    _safeSetText(_delayController, tuning.delay.toStringAsFixed(1));
    _safeSetText(_gainController, tuning.gainDb.toStringAsFixed(1));
    
    _phaseInvert = tuning.phaseInvert;
    _isStereoLinked = tuning.isStereoLinked;
    _isTuningLocked = tuning.isTuningLocked;
    
    for (int i = 0; i < 8; i++) {
       _bandEnabled[i] = tuning.bandEnabled[i];
       _bandTypes[i] = tuning.bandTypes[i];
       _bandSlopes[i] = tuning.bandSlopes.length == 8 ? tuning.bandSlopes[i] : 12;
       
       _safeSetText(_freqControllers[i], tuning.freqs[i].toStringAsFixed(1));
       _safeSetText(_gainControllers[i], tuning.gains[i].toStringAsFixed(1));
       _safeSetText(_qControllers[i], tuning.qs[i].toStringAsFixed(3));
    }
    _updateAutoScale(force: true);
    setState(() {});
  }

  /// EQ 화면의 텍스트 컨트롤러가 저장된 값으로 채워졌는가.
  ///
  /// 이게 없으면 위젯이 만들어지자마자(컨트롤러가 빈 문자열인 상태에서)
  /// _saveCurrentState가 돌 수 있는데, 그때 freq 파싱이 실패해 폴백
  /// 1000.0이 8밴드에 전부 박힌다. 그 값이 튜닝 상태를 덮어쓰고,
  /// _disarmEditedAutoBands는 그걸 "사람이 고쳤다"로 읽어 자동 소유권까지
  /// 전부 해제해 버린다. 결과적으로 스피커를 움직여도 EQ가 영영 갱신되지
  /// 않았다(실기 계측: 도착한 밴드가 전부 Bell/1000Hz/on=false).
  bool _stateLoaded = false;

  void _saveCurrentState() {
    if (!_stateLoaded) return;
    // 자동/수동 플래그는 로컬 편집 버퍼에 없다. 저장된 값을 그대로 실어
    // 보내지 않으면 생성자 기본값(슬롯 0~4 무장)이 들어가서, 저장할 때마다
    // 엔지니어가 수동으로 떼어놓은 밴드가 도로 자동으로 돌아가 버린다.
    final storedTuning =
        ref.read(tuningStateProvider.notifier).getTuning(_selectedChannel);
    final storedAuto = storedTuning.bandAuto;

    final tuning = ChannelTuningState(
      delay: double.tryParse(_delayController.text) ?? 0.0,
      phaseInvert: _phaseInvert,
      gainDb: double.tryParse(_gainController.text) ?? 0.0,
      bandEnabled: List.from(_bandEnabled),
      bandAuto: List.from(storedAuto),
      gainAuto: storedTuning.gainAuto,
      delayAuto: storedTuning.delayAuto,
      bandTypes: List.from(_bandTypes),
      bandSlopes: List.from(_bandSlopes),
      freqs: _freqControllers
          .map((c) => double.tryParse(c.text) ?? 1000.0)
          .toList(),
      gains: _gainControllers
          .map((c) => double.tryParse(c.text) ?? 0.0)
          .toList(),
      qs: _qControllers.map((c) => double.tryParse(c.text) ?? 0.707).toList(),
      isStereoLinked: _isStereoLinked,
      isTuningLocked: _isTuningLocked,
    );
    ref.read(tuningStateProvider.notifier).saveTuning(_selectedChannel, tuning);

    // Sync partner channel's state if stereo link is involved
    int partnerChannel = _selectedChannel % 2 != 0
        ? _selectedChannel + 1
        : _selectedChannel - 1;

    if (_isStereoLinked) {
      // 스테레오 링크는 EQ 커브를 공유하자는 뜻이지, 짝 채널의 물리 배치를
      // 무시하자는 뜻이 아니다. 딜레이/게인/위상은 스피커 위치에서 나오는
      // 값이라 채널마다 다르므로 짝 채널 것을 그대로 둔다. 예전에는 튜닝
      // 전체를 복사해서, 링크가 켜진 채 Mono-2를 저장하면 Mono-1의 타임
      // 얼라인먼트와 게인까지 Mono-2 값으로 덮어써졌다.
      final partner = ref
          .read(tuningStateProvider.notifier)
          .getTuning(partnerChannel);
      ref.read(tuningStateProvider.notifier).saveTuning(
            partnerChannel,
            tuning.copyWith(
              delay: partner.delay,
              gainDb: partner.gainDb,
              phaseInvert: partner.phaseInvert,
              gainAuto: partner.gainAuto,
              delayAuto: partner.delayAuto,
            ),
          );
    } else {
      // If unlinked, just ensure the partner channel also unlinks its UI state without changing its eq values.
      final partnerTuning = ref
          .read(tuningStateProvider.notifier)
          .getTuning(partnerChannel);
      if (partnerTuning.isStereoLinked) {
        ref
            .read(tuningStateProvider.notifier)
            .saveTuning(
              partnerChannel,
              partnerTuning.copyWith(isStereoLinked: false),
            );
      }
    }
  }

  @override
  void dispose() {
    _scaleController.dispose();
    _throttleTimer?.cancel();
    _delayController.dispose();
    _gainController.dispose();
    for (var c in _freqControllers) {
      c.dispose();
    }
    for (var c in _gainControllers) {
      c.dispose();
    }
    for (var c in _qControllers) {
      c.dispose();
    }
    for (final node in _stepperFocusNodes.values) {
      node.dispose();
    }
    super.dispose();
  }

  void _sendThrottledUpdate() {
    if (_throttleTimer?.isActive ?? false) return;
    _throttleTimer = Timer(const Duration(milliseconds: 50), () {
      _applyTuning(silent: true);
    });
  }

  void _applyTuning({bool silent = false}) {
    try {
      _saveCurrentState(); // Save to Riverpod so it persists

      final double delay = double.tryParse(_delayController.text) ?? 0.0;
      final double gain = double.tryParse(_gainController.text) ?? 0.0;
      final bool phaseInvert = _phaseInvert;

      final List<EqBand> bands = [];
      for (int i = 0; i < 8; i++) {
        final double freq = double.tryParse(_freqControllers[i].text) ?? 1000.0;
        final double g = double.tryParse(_gainControllers[i].text) ?? 0.0;
        final double q = double.tryParse(_qControllers[i].text) ?? 0.707;
        bands.add(
          EqBand(
            enabled: _bandEnabled[i],
            freq: freq,
            gain: g,
            qFactor: q,
            filterType: _bandTypes[i],
            slopeDbPerOct: _bandSlopes[i],
          ),
        );
      }

      int targetChannel1 = _selectedChannel - 1;
      final tunings = <ChannelTuningParams>[
        ChannelTuningParams(
          channel: targetChannel1,
          delayMs: delay,
          eqBands: bands,
          phaseInvert: phaseInvert,
          gainDb: gain,
        ),
      ];
      // 채널 리버브 센드는 여기서 보내지 않는다. 스피커 인스펙터
      // (SpeakerNode.reverbSend -> speaker_layout_state) 한 곳에서만 관리한다.
      //
      // 예전에는 화면에 그려지지도 않는 컨트롤러 값(보통 0)을 이 튜닝을
      // 적용할 때마다 apiSetChannelReverbSend로 보냈다. 같은 백엔드 값을 두
      // 곳이 쓰고 있었기 때문에, 센드를 소리에 반영하면 FX에서 EQ·게인·
      // 딜레이를 만질 때마다 인스펙터에서 설정한 센드가 0으로 덮어써진다.

      if (_isStereoLinked) {
        int targetChannel2 = _selectedChannel % 2 != 0
            ? targetChannel1 + 1
            : targetChannel1 - 1;
        tunings.add(
          ChannelTuningParams(
            channel: targetChannel2,
            delayMs: delay,
            eqBands: bands,
            phaseInvert: phaseInvert,
            gainDb: gain,
          ),
        );
      }
      apiApplyAllChannelTunings(tunings: tunings);

      if (!silent && mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          const SnackBar(
            content: Text('Mixer 설정이 적용되었습니다.'),
            backgroundColor: AppColors.success,
            duration: Duration(seconds: 2),
          ),
        );
        Navigator.of(context).pop();
      }
    } catch (e) {
      if (!silent && mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(
            content: Text('잘못된 입력값입니다. 숫자를 입력해주세요. ($e)'),
            backgroundColor: AppColors.danger,
          ),
        );
      }
    }
  }

  // Coordinate mapping
  double _freqToX(double freq, double width) {
    freq = freq.clamp(minFreq, maxFreq);
    final minLog = math.log(minFreq);
    final maxLog = math.log(maxFreq);
    return ((math.log(freq) - minLog) / (maxLog - minLog)) * width;
  }

  double _xToFreq(double x, double width) {
    final t = (x / width).clamp(0.0, 1.0);
    final minLog = math.log(minFreq);
    final maxLog = math.log(maxFreq);
    return math.exp(minLog + t * (maxLog - minLog));
  }

  double _gainToY(double gain, double height) {
    gain = gain.clamp(-_currentMaxDb, _currentMaxDb);
    return (height / 2.0) - (gain / _currentMaxDb) * (height / 2.0);
  }

  int _findClosestBandIndex(Offset localPosition, Size size) {
    double bestDist = double.infinity;
    int bestIndex = -1;

    for (int i = 0; i < 8; i++) {
      if (!_bandEnabled[i] && i != _activeBandIndex) continue;
      double freq = double.tryParse(_freqControllers[i].text) ?? 1000.0;
      double gain = double.tryParse(_gainControllers[i].text) ?? 0.0;

      double px = _freqToX(freq, size.width);
      double py = _gainToY(gain, size.height);

      double dist = math.sqrt(
        math.pow(px - localPosition.dx, 2) + math.pow(py - localPosition.dy, 2),
      );
      if (dist < 32.0 && dist < bestDist) {
        bestDist = dist;
        bestIndex = i;
      }
    }
    return bestIndex;
  }

  void _handleHover(PointerEvent event, BoxConstraints constraints) {
    if (_isDragging) return;
    int closest = _findClosestBandIndex(
      event.localPosition,
      Size(constraints.maxWidth, constraints.maxHeight),
    );
    if (_hoverIndex != closest) {
      setState(() {
        _hoverIndex = closest;
      });
    }
  }

  static const List<Color> _bandColors = [
    Color(0xFFE05656), // 1: Red
    Color(0xFFF39C12), // 2: Orange
    Color(0xFFF1C40F), // 3: Yellow
    Color(0xFF2ECC71), // 4: Green
    Color(0xFF1ABC9C), // 5: Cyan/Teal
    Color(0xFF3498DB), // 6: Sky Blue
    Color(0xFF9B59B6), // 7: Purple
    Color(0xFFE84393), // 8: Magenta/Pink
  ];

  static const Color _dialogBg = Color(0xFF1E2229);
  static const Color _graphBg = Color(0xFF111620);
  static const Color _graphBorder = Color(0xFF1E2C3D);
  static const Color _inputBg = Color(0xFF15181E);
  static const Color _inputBorder = Color(0xFF2F3542);
  static const Color _activeCyan = Color(0xFF00D2FF);

  // --- UI Components ---

  Widget _buildStepperBox({
    required TextEditingController controller,
    required VoidCallback onStepUp,
    required VoidCallback onStepDown,
    required ValueChanged<String> onChanged,
    double width = 80,
    double height = 36,
    bool isSigned = false,
  }) {
    return Container(
      width: width,
      height: height,
      decoration: BoxDecoration(
        color: _inputBg,
        borderRadius: BorderRadius.circular(6),
        border: Border.all(color: _inputBorder, width: 1),
      ),
      child: Row(
        children: [
          Expanded(
            child: TextField(
              controller: controller,
              focusNode: _focusNodeFor(controller),
              textAlign: TextAlign.center,
              style: const TextStyle(
                color: Colors.white,
                fontSize: 13,
                fontWeight: FontWeight.w500,
              ),
              keyboardType: TextInputType.numberWithOptions(
                decimal: true,
                signed: isSigned,
              ),
              decoration: const InputDecoration(
                isDense: true,
                contentPadding: EdgeInsets.symmetric(horizontal: 4, vertical: 8),
                border: InputBorder.none,
              ),
              inputFormatters: [
                FilteringTextInputFormatter.allow(
                  isSigned ? RegExp(r'^-?\d*\.?\d*') : RegExp(r'^\d*\.?\d*'),
                ),
              ],
              onChanged: onChanged,
            ),
          ),
          Container(
            width: 18,
            decoration: const BoxDecoration(
              border: Border(left: BorderSide(color: _inputBorder, width: 1)),
            ),
            child: Column(
              children: [
                Expanded(
                  child: InkWell(
                    onTap: onStepUp,
                    child: const Center(
                      child: Icon(Icons.keyboard_arrow_up, size: 12, color: Colors.white70),
                    ),
                  ),
                ),
                Container(height: 1, color: _inputBorder),
                Expanded(
                  child: InkWell(
                    onTap: onStepDown,
                    child: const Center(
                      child: Icon(Icons.keyboard_arrow_down, size: 12, color: Colors.white70),
                    ),
                  ),
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildBandToggle(int index) {
    final bool isSelected = _activeBandIndex == index;
    final bool isEnabled = _bandEnabled[index];

    return GestureDetector(
      onTap: () {
        setState(() {
          _activeBandIndex = index;
        });
      },
      onSecondaryTap: () {
        setState(() {
          _bandEnabled[index] = !isEnabled;
          _activeBandIndex = index;
          _saveCurrentState();
          _sendThrottledUpdate();
        });
      },
      onDoubleTap: () {
        setState(() {
          _bandEnabled[index] = !isEnabled;
          _activeBandIndex = index;
          _saveCurrentState();
          _sendThrottledUpdate();
        });
      },
      child: Tooltip(
        message: 'Band ${index + 1} (${isEnabled ? "Active" : "Bypassed"})\n클릭: 선택 / 더블클릭: 활성화 토글',
        child: Container(
          width: 26,
          height: 26,
          margin: const EdgeInsets.symmetric(horizontal: 2.5),
          alignment: Alignment.center,
          decoration: BoxDecoration(
            // 1. 선택된 밴드: 선명한 시안(Cyan) 포인트 컬러 채우기
            //    선택 안 된 밴드: 차분한 다크 차콜 배경
            color: isSelected
                ? const Color(0xFF00E5FF)
                : (isEnabled ? const Color(0xFF22242B) : const Color(0xFF16181E)),
            borderRadius: BorderRadius.circular(6),
            border: Border.all(
              color: isSelected ? const Color(0xFF00E5FF) : Colors.white12,
              width: 1.2,
            ),
            boxShadow: isSelected
                ? [
                    BoxShadow(
                      color: const Color(0xFF00E5FF).withValues(alpha: 0.35),
                      blurRadius: 6,
                      spreadRadius: 1,
                    )
                  ]
                : null,
          ),
          child: Text(
            '${index + 1}',
            textAlign: TextAlign.center,
            style: TextStyle(
              // 선택 시 검정 글씨, 평소에는 은은한 화이트 글씨
              color: isSelected
                  ? Colors.black
                  : (isEnabled ? Colors.white70 : Colors.white30),
              fontSize: 11,
              fontWeight: isSelected ? FontWeight.bold : FontWeight.w600,
              height: 1.0,
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildActiveBandControls() {
    final int idx = _activeBandIndex;
    final Color bandColor = _bandColors[idx];
    final bool isEnabled = _bandEnabled[idx];

    final double currentFreq =
        double.tryParse(_freqControllers[idx].text) ?? 1000.0;
    final double currentGain =
        double.tryParse(_gainControllers[idx].text) ?? 0.0;
    final double currentQ =
        double.tryParse(_qControllers[idx].text) ?? 0.707;

    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 10),
      decoration: BoxDecoration(
        color: const Color(0xFF1E1E24),
        borderRadius: BorderRadius.circular(16),
        boxShadow: [
          BoxShadow(
            color: Colors.black.withValues(alpha: 0.35),
            blurRadius: 10,
            offset: const Offset(0, 4),
          ),
        ],
      ),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.center,
        children: [
          // 1. Left Section: Band Power + Filter Type + Slope
          SizedBox(
            width: 170,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              mainAxisSize: MainAxisSize.min,
              children: [
                Row(
                  children: [
                    // Power Toggle Button
                    InkWell(
                      borderRadius: BorderRadius.circular(14),
                      onTap: () {
                        setState(() {
                          _bandEnabled[idx] = !_bandEnabled[idx];
                          _saveCurrentState();
                          _updateAutoScale();
                          _sendThrottledUpdate();
                        });
                      },
                      child: Container(
                        width: 26,
                        height: 26,
                        decoration: BoxDecoration(
                          shape: BoxShape.circle,
                          color: isEnabled
                              ? bandColor.withValues(alpha: 0.25)
                              : const Color(0xFF282E3A),
                          border: Border.all(
                            color: isEnabled ? bandColor : const Color(0xFF4A5568),
                            width: 1.5,
                          ),
                        ),
                        child: Icon(
                          Icons.power_settings_new,
                          size: 15,
                          color: isEnabled ? bandColor : Colors.white38,
                        ),
                      ),
                    ),
                    const SizedBox(width: 8),
                    // Band Label Pill
                    Container(
                      padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 2),
                      decoration: BoxDecoration(
                        color: bandColor.withValues(alpha: 0.15),
                        borderRadius: BorderRadius.circular(10),
                        border: Border.all(color: bandColor.withValues(alpha: 0.5), width: 1),
                      ),
                      child: Text(
                        'Band ${idx + 1}',
                        style: TextStyle(
                          color: bandColor,
                          fontSize: 11,
                          fontWeight: FontWeight.bold,
                        ),
                      ),
                    ),
                  ],
                ),
                const SizedBox(height: 8),
                // Filter Type Dropdown
                Container(
                  height: 30,
                  padding: const EdgeInsets.symmetric(horizontal: 8),
                  decoration: BoxDecoration(
                    color: const Color(0xFF15181E),
                    borderRadius: BorderRadius.circular(6),
                    border: Border.all(color: const Color(0xFF374151), width: 1),
                  ),
                  child: DropdownButtonHideUnderline(
                    child: DropdownButton<EqType>(
                      value: _bandTypes[idx],
                      dropdownColor: const Color(0xFF1E2229),
                      isDense: true,
                      isExpanded: true,
                      icon: const Icon(Icons.arrow_drop_down, color: Colors.white70, size: 18),
                      style: const TextStyle(
                        color: Colors.white,
                        fontSize: 12,
                        fontWeight: FontWeight.w500,
                      ),
                      items: const [
                        DropdownMenuItem(
                          value: EqType.bell,
                          child: Text('Bell'),
                        ),
                        DropdownMenuItem(
                          value: EqType.lowCut,
                          child: Text('Low Cut'),
                        ),
                        DropdownMenuItem(
                          value: EqType.highCut,
                          child: Text('High Cut'),
                        ),
                        DropdownMenuItem(
                          value: EqType.lowShelf,
                          child: Text('Low Shelf'),
                        ),
                        DropdownMenuItem(
                          value: EqType.highShelf,
                          child: Text('High Shelf'),
                        ),
                        DropdownMenuItem(
                          value: EqType.notch,
                          child: Text('Notch'),
                        ),
                      ],
                      onChanged: (val) {
                        if (val != null) {
                          setState(() {
                            _bandTypes[idx] = val;
                            _saveCurrentState();
                            _updateAutoScale();
                            _sendThrottledUpdate();
                          });
                        }
                      },
                    ),
                  ),
                ),
                const SizedBox(height: 6),
                // Slope Dropdown / Indicator
                if (_bandTypes[idx] == EqType.lowCut || _bandTypes[idx] == EqType.highCut)
                  Container(
                    height: 24,
                    padding: const EdgeInsets.symmetric(horizontal: 6),
                    decoration: BoxDecoration(
                      color: const Color(0xFF15181E),
                      borderRadius: BorderRadius.circular(4),
                      border: Border.all(color: const Color(0xFF374151), width: 1),
                    ),
                    child: DropdownButtonHideUnderline(
                      child: DropdownButton<int>(
                        value: _bandSlopes[idx],
                        dropdownColor: const Color(0xFF1E2229),
                        isDense: true,
                        icon: const Icon(Icons.arrow_drop_down, size: 16, color: _activeCyan),
                        style: const TextStyle(
                          color: _activeCyan,
                          fontSize: 11,
                          fontWeight: FontWeight.bold,
                        ),
                        items: const [
                          DropdownMenuItem(
                            value: 12,
                            child: Text('12 dB/oct'),
                          ),
                          DropdownMenuItem(
                            value: 18,
                            child: Text('18 dB/oct'),
                          ),
                          DropdownMenuItem(
                            value: 24,
                            child: Text('24 dB/oct'),
                          ),
                        ],
                        onChanged: (val) {
                          if (val != null) {
                            setState(() {
                              _bandSlopes[idx] = val;
                              _saveCurrentState();
                              _sendThrottledUpdate();
                            });
                          }
                        },
                      ),
                    ),
                  )
                else
                  const Padding(
                    padding: EdgeInsets.symmetric(vertical: 4, horizontal: 2),
                    child: Text(
                      'Slope: N/A',
                      style: TextStyle(
                        color: Colors.white24,
                        fontSize: 10,
                      ),
                    ),
                  ),
              ],
            ),
          ),

          // Vertical Separator
          Container(
            width: 1,
            height: 90,
            margin: const EdgeInsets.symmetric(horizontal: 14),
            color: Colors.white12,
          ),

          // 2. Center Section: 3 Pro-Q 3 Style Rotary Knobs (FREQ, GAIN, Q)
          Expanded(
            child: Row(
              mainAxisAlignment: MainAxisAlignment.spaceEvenly,
              children: [
                // FREQ Knob
                _AbletonKnob(
                  title: 'FREQ',
                  minLabel: '10 Hz',
                  maxLabel: '30 kHz',
                  value: currentFreq.clamp(10.0, 30000.0),
                  min: 10.0,
                  max: 30000.0,
                  isLogarithmic: true,
                  activeColor: bandColor,
                  onChanged: (val) {
                    setState(() {
                      _freqControllers[idx].text = val.toStringAsFixed(1);
                      _saveCurrentState();
                      _sendThrottledUpdate();
                    });
                  },
                  onEditingComplete: () {
                    _saveCurrentState();
                    _updateAutoScale();
                    _sendThrottledUpdate();
                  },
                ),
                // GAIN Knob
                _AbletonKnob(
                  title: 'GAIN',
                  minLabel: '-30',
                  maxLabel: '+30',
                  value: currentGain.clamp(-30.0, 30.0),
                  min: -30.0,
                  max: 30.0,
                  isBipolar: true,
                  activeColor: bandColor,
                  isEnabled: isEnabled,
                  onChanged: (val) {
                    setState(() {
                      _gainControllers[idx].text = val.toStringAsFixed(1);
                      _saveCurrentState();
                      _updateAutoScale();
                      _sendThrottledUpdate();
                    });
                  },
                  onEditingComplete: () {
                    _saveCurrentState();
                    _updateAutoScale();
                    _sendThrottledUpdate();
                  },
                ),
                // Q Knob
                _AbletonKnob(
                  title: 'Q',
                  minLabel: '0.025',
                  maxLabel: '40',
                  value: currentQ.clamp(0.025, 40.0),
                  min: 0.025,
                  max: 40.0,
                  isLogarithmic: true,
                  activeColor: bandColor,
                  onChanged: (val) {
                    setState(() {
                      _qControllers[idx].text = val.toStringAsFixed(3);
                      _saveCurrentState();
                      _sendThrottledUpdate();
                    });
                  },
                  onEditingComplete: () {
                    _saveCurrentState();
                    _sendThrottledUpdate();
                  },
                ),
              ],
            ),
          ),

          // Vertical Separator
          Container(
            width: 1,
            height: 90,
            margin: const EdgeInsets.symmetric(horizontal: 14),
            color: Colors.white12,
          ),

          // 3. Right Section: Quick Band Actions (Invert, Reset, Delete)
          SizedBox(
            width: 70,
            child: Column(
              mainAxisAlignment: MainAxisAlignment.center,
              children: [
                IconButton(
                  tooltip: 'Invert Gain (±)',
                  icon: const Icon(Icons.swap_vert, color: Colors.white70, size: 20),
                  onPressed: () {
                    setState(() {
                      double g = double.tryParse(_gainControllers[idx].text) ?? 0.0;
                      _gainControllers[idx].text = (-g).toStringAsFixed(1);
                      _saveCurrentState();
                      _updateAutoScale();
                      _sendThrottledUpdate();
                    });
                  },
                ),
                IconButton(
                  tooltip: 'Reset Band Defaults (자동 계산으로 되돌림)',
                  icon: const Icon(Icons.refresh, color: Colors.white70, size: 19),
                  onPressed: () {
                    setState(() {
                      _gainControllers[idx].text = '0.0';
                      _qControllers[idx].text = '0.707';
                      _bandTypes[idx] = EqType.bell;
                      _saveCurrentState();
                      // 초기화는 "이 밴드를 자동 계산에 다시 맡긴다"는 뜻이다.
                      //
                      // _saveCurrentState는 사람이 값을 바꾼 밴드를 자동에서
                      // 떼어내는 경로라서, 초기화 버튼을 누르면 그 밴드가 수동으로
                      // 고정돼 버렸다. 그래서 EQ를 전부 초기화한 뒤로는 스피커를
                      // 움직여도 EQ가 다시 채워지지 않았다(실기 보고).
                      if (idx < kAutoEqSlotCount) {
                        ref
                            .read(tuningStateProvider.notifier)
                            .rearmAutoBand(_selectedChannel, idx);
                        _loadStateForChannel(_selectedChannel);
                      }
                      _updateAutoScale();
                      _sendThrottledUpdate();
                    });
                  },
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildInteractiveEqCurve() {
    List<double> freqs = [];
    List<double> gains = [];
    List<double> qs = [];
    for (int i = 0; i < 8; i++) {
      freqs.add(double.tryParse(_freqControllers[i].text) ?? 1000.0);
      gains.add(double.tryParse(_gainControllers[i].text) ?? 0.0);
      qs.add(double.tryParse(_qControllers[i].text) ?? 0.707);
    }

    return Container(
      height: 330,
      width: double.infinity,
      decoration: BoxDecoration(
        color: _graphBg,
        border: Border.all(color: _graphBorder, width: 1.2),
        borderRadius: BorderRadius.circular(8),
      ),
      child: ClipRRect(
        borderRadius: BorderRadius.circular(8),
        child: LayoutBuilder(
          builder: (context, constraints) {
            return Listener(
              onPointerDown: (event) {
                if (event.buttons == kSecondaryMouseButton) {
                  int bandIdx = _findClosestBandIndex(
                    event.localPosition,
                    Size(constraints.maxWidth, constraints.maxHeight),
                  );
                  if (bandIdx != -1) {
                    _showBandContextMenu(context, event.position, bandIdx);
                  } else if (_activeBandIndex != -1) {
                    _showBandContextMenu(context, event.position, _activeBandIndex);
                  }
                  return;
                }

                if (event.buttons == kPrimaryMouseButton) {
                  int bestIndex = _findClosestBandIndex(
                    event.localPosition,
                    Size(constraints.maxWidth, constraints.maxHeight),
                  );
                  if (bestIndex != -1) {
                    setState(() {
                      _activeBandIndex = bestIndex;
                      _bandEnabled[bestIndex] = true;
                      _isDragging = true;
                      _dragStartPos = event.localPosition;
                      _dragStartGain = double.tryParse(_gainControllers[bestIndex].text) ?? 0.0;
                    });
                    double newFreq = _xToFreq(event.localPosition.dx, constraints.maxWidth).clamp(minFreq, maxFreq);
                    setState(() {
                      _freqControllers[_activeBandIndex].text = newFreq.toStringAsFixed(1);
                    });
                    _saveCurrentState();
                    _updateAutoScale();
                    _sendThrottledUpdate();
                  }
                }
              },
              onPointerMove: (event) {
                _handleHover(event, constraints);
                if (_isDragging && _activeBandIndex != -1) {
                  double newFreq = _xToFreq(event.localPosition.dx, constraints.maxWidth).clamp(minFreq, maxFreq);
                  double deltaY = event.localPosition.dy - _dragStartPos.dy;
                  double deltaGain = -(deltaY / constraints.maxHeight) * (2.0 * _currentMaxDb);
                  double newGain = (_dragStartGain + deltaGain).clamp(minGain, maxGain);

                  setState(() {
                    _freqControllers[_activeBandIndex].text = newFreq.toStringAsFixed(1);
                    _gainControllers[_activeBandIndex].text = newGain.toStringAsFixed(1);
                  });
                  _dragStartPos = event.localPosition;
                  _dragStartGain = newGain;

                  _saveCurrentState();
                  _updateAutoScale();
                  _sendThrottledUpdate();
                }
              },
              onPointerUp: (event) {
                if (_isDragging) {
                  setState(() => _isDragging = false);
                  _saveCurrentState();
                  _updateAutoScale();
                  _applyTuning(silent: true);
                }
              },
              onPointerCancel: (event) {
                if (_isDragging) {
                  setState(() => _isDragging = false);
                  _saveCurrentState();
                  _updateAutoScale();
                  _applyTuning(silent: true);
                }
              },
              onPointerSignal: (pointerSignal) {
                if (pointerSignal is PointerScrollEvent) {
                  int targetBand = _hoverIndex != -1 ? _hoverIndex : _activeBandIndex;
                  if (targetBand == -1 || !_bandEnabled[targetBand]) {
                    targetBand = _findClosestBandIndex(
                      pointerSignal.localPosition,
                      Size(constraints.maxWidth, constraints.maxHeight),
                    );
                  }

                  if (targetBand != -1 && _bandEnabled[targetBand]) {
                    double currentQ = double.tryParse(_qControllers[targetBand].text) ?? 0.707;
                    // Scroll up -> increase Q (narrower filter), Scroll down -> decrease Q (wider filter)
                    double delta = pointerSignal.scrollDelta.dy < 0 ? 0.05 : -0.05;
                    double newQ = (currentQ + delta).clamp(0.025, 40.0);
                    setState(() {
                      _activeBandIndex = targetBand;
                      _qControllers[targetBand].text = newQ.toStringAsFixed(3);
                    });
                    _sendThrottledUpdate();
                  }
                }
              },
              onPointerPanZoomUpdate: (event) {
                int targetBand = _hoverIndex != -1 ? _hoverIndex : _activeBandIndex;
                if (targetBand == -1 || !_bandEnabled[targetBand]) {
                  targetBand = _findClosestBandIndex(
                    event.localPosition,
                    Size(constraints.maxWidth, constraints.maxHeight),
                  );
                }

                if (targetBand != -1 && _bandEnabled[targetBand]) {
                  double currentQ = double.tryParse(_qControllers[targetBand].text) ?? 0.707;
                  double delta = 0.0;
                  if (event.scale != 1.0) {
                    delta = (event.scale - 1.0) * 0.2;
                  } else if (event.panDelta.dy != 0) {
                    delta = event.panDelta.dy < 0 ? 0.02 : -0.02;
                  }
                  if (delta.abs() > 0.0001) {
                    double newQ = (currentQ + delta).clamp(0.025, 40.0);
                    setState(() {
                      _activeBandIndex = targetBand;
                      _qControllers[targetBand].text = newQ.toStringAsFixed(3);
                    });
                    _sendThrottledUpdate();
                  }
                }
              },
              child: MouseRegion(
                onHover: (event) => _handleHover(event, constraints),
                onExit: (_) => setState(() => _hoverIndex = -1),
                child: Stack(
                  children: [
                    // Dynamic Background Grid with animated display scale
                    CustomPaint(
                      painter: _EqGridPainter(
                        minFreq: minFreq,
                        maxFreq: maxFreq,
                        renderedMaxDb: _currentMaxDb,
                      ),
                      size: Size(
                        constraints.maxWidth,
                        constraints.maxHeight,
                      ),
                    ),
                    // Dynamic Curve, Rainbow Master Stroke, Fills, Nodes and Tooltips
                    CustomPaint(
                      painter: _EqCurvePainter(
                        activeBandIndex: _activeBandIndex,
                        hoverIndex: _hoverIndex,
                        isDragging: _isDragging,
                        bandEnabled: _bandEnabled,
                        bandTypes: _bandTypes,
                        bandSlopes: _bandSlopes,
                        freqs: freqs,
                        gains: gains,
                        qs: qs,
                        minFreq: minFreq,
                        maxFreq: maxFreq,
                        renderedMaxDb: _currentMaxDb,
                        bandColors: _bandColors,
                      ),
                      size: Size(constraints.maxWidth, constraints.maxHeight),
                    ),
                    // Display Range Badge at bottom right
                    Positioned(
                      right: 10,
                      bottom: 10,
                      child: _buildDisplayRangeBadge(),
                    ),
                  ],
                ),
              ),
            );
          },
        ),
      ),
    );
  }

  Widget _buildDisplayRangeBadge() {
    String label = _isAutoScale
        ? 'Auto (${_targetMaxDb.toInt()} dB)'
        : '${_targetMaxDb.toInt()} dB';

    return Container(
      height: 24,
      decoration: BoxDecoration(
        color: const Color(0xDD1E2229),
        borderRadius: BorderRadius.circular(12),
        border: Border.all(color: Colors.white24, width: 1),
      ),
      child: PopupMenuButton<dynamic>(
        tooltip: 'Display Range',
        color: const Color(0xFF1E2229),
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(8)),
        offset: const Offset(0, -180),
        onSelected: (val) {
          if (val == 'auto') {
            _toggleAutoScale(!_isAutoScale);
          } else if (val is double) {
            _setManualScale(val);
          }
        },
        itemBuilder: (context) => [
          PopupMenuItem(
            value: 'auto',
            child: Row(
              children: [
                Icon(_isAutoScale ? Icons.check : null,
                    size: 16, color: _activeCyan),
                const SizedBox(width: 8),
                const Text('Auto Scale',
                    style: TextStyle(color: Colors.white, fontSize: 13)),
              ],
            ),
          ),
          const PopupMenuDivider(),
          ...[3.0, 6.0, 12.0, 30.0].map((db) => PopupMenuItem(
                value: db,
                child: Row(
                  children: [
                    Icon(
                        !_isAutoScale && _targetMaxDb == db
                            ? Icons.check
                            : null,
                        size: 16,
                        color: _activeCyan),
                    const SizedBox(width: 8),
                    Text('±${db.toInt()} dB',
                        style: const TextStyle(
                            color: Colors.white, fontSize: 13)),
                  ],
                ),
              )),
        ],
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 2),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              Text(
                label,
                style: const TextStyle(
                  color: Colors.white70,
                  fontSize: 11,
                  fontWeight: FontWeight.w600,
                ),
              ),
              const SizedBox(width: 4),
              const Icon(Icons.arrow_drop_down,
                  color: Colors.white70, size: 14),
            ],
          ),
        ),
      ),
    );
  }

  /// 채널 목록이 0개일 때 보여줄 이유. `outputChannelsProvider`가 조회 중/
  /// 장치 없음/조회 실패를 구분해 주므로 그대로 문구로 옮긴다.
  String _emptyChannelReason(OutputChannelsState channels) {
    switch (channels.status) {
      case OutputChannelsStatus.loading:
        return '채널 조회 중...';
      case OutputChannelsStatus.noDevice:
        return '출력 장치 없음';
      case OutputChannelsStatus.error:
        return '채널 조회 실패';
      case OutputChannelsStatus.ready:
        return '출력 채널 없음';
    }
  }

  @override
  Widget build(BuildContext context) {
    ref.listen(tuningStateProvider, (previous, next) {
      if (!_isTuningLocked) {
        final currentTuning = next[_selectedChannel];
        if (currentTuning != null) {
          _loadStateForChannel(_selectedChannel);
        }
      }
    });

    // 채널 목록은 실제 인식된 오디오 인터페이스 출력이 유일한 진실 원천이다.
    // 예전에는 engineState.outputChannelCount로 폴백해서 이름 없는 채널이
    // 생기고 다른 UI와 개수가 어긋날 수 있었다.
    final outputChannels = ref.watch(outputChannelsProvider);
    final hwChannels = outputChannels.channelNames;
    // FX는 드라이버 내부 가상 채널(DAW 리턴 등)에 걸어봐야 물리적으로 나가는
    // 소리가 없으므로 물리 채널만 제시한다. 인덱스는 하드웨어 인덱스를 유지한다.
    final selectable = physicalOutputChannelIndices(hwChannels);
    final int maxChannels = selectable.length;

    // _selectedChannel은 이 모달 내부에서만 1-based다(레거시).
    // 선택값이 물리 채널 목록에 없으면(가상 채널이거나 범위 초과) 첫 물리
    // 채널로 되돌린다. 그러지 않으면 DropdownButton이 assert로 죽는다.
    int safeSelectedChannel = _selectedChannel;
    if (!selectable.contains(safeSelectedChannel - 1)) {
      safeSelectedChannel = selectable.isEmpty ? 1 : selectable.first + 1;
    }

    return Dialog(
      backgroundColor: _dialogBg,
      insetPadding: const EdgeInsets.symmetric(horizontal: 24, vertical: 20),
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(12),
        side: const BorderSide(color: Color(0xFF2E3846), width: 1),
      ),
      child: Container(
        width: 980,
        padding: const EdgeInsets.symmetric(horizontal: 24, vertical: 20),
        child: SingleChildScrollView(
          child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            // Window Title Header
            const Center(
              child: Text(
                '출력 채널 Mixer (Delay, Phase & EQ Eight)',
                style: TextStyle(
                  color: Colors.white,
                  fontSize: 14,
                  fontWeight: FontWeight.w600,
                ),
              ),
            ),
            const SizedBox(height: 14),

            // Top Row: Channel, Link, Phase, Gain, Delay Control Row
            Row(
              crossAxisAlignment: CrossAxisAlignment.end,
              children: [
                // 1. Channel Selector
                Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    const Text(
                      '채널',
                      style: TextStyle(
                        color: Colors.white70,
                        fontSize: 12,
                        fontWeight: FontWeight.w500,
                      ),
                    ),
                    const SizedBox(height: 6),
                    Container(
                      width: 170,
                      height: 36,
                      padding: const EdgeInsets.symmetric(horizontal: 10),
                      decoration: BoxDecoration(
                        color: _inputBg,
                        borderRadius: BorderRadius.circular(6),
                        border: Border.all(color: _inputBorder, width: 1),
                      ),
                      // 채널이 0개면(장치 미인식/조회 실패) 드롭다운을 띄우면
                      // value가 items에 없어 assert로 죽는다. 이유를 문구로
                      // 보여준다.
                      child: maxChannels == 0
                          ? Center(
                              child: Text(
                                _emptyChannelReason(outputChannels),
                                style: const TextStyle(
                                  color: Colors.orangeAccent,
                                  fontSize: 11,
                                ),
                                overflow: TextOverflow.ellipsis,
                              ),
                            )
                          : DropdownButtonHideUnderline(
                        child: DropdownButton<int>(
                          value: safeSelectedChannel,
                          dropdownColor: const Color(0xFF1E2229),
                          isDense: true,
                          isExpanded: true,
                          icon: const Icon(Icons.arrow_drop_down, color: Colors.white70),
                          style: const TextStyle(
                            color: Colors.white,
                            fontSize: 13,
                            fontWeight: FontWeight.w500,
                          ),
                          // 라벨은 다른 UI(스피커 레이아웃/인스펙터, 트랙
                          // 라우팅)와 같은 `Ch-N (하드웨어 이름)` 규약을 쓴다.
                          // 예전의 'Channel N (L) • 이름' 형식은 화면마다 채널
                          // 이름이 달라 보이게 만들었다. L/R 표기는 짝수/홀수
                          // 추정에 불과했고 개별 채널 단위라는 규칙과 어긋나서
                          // 뺐다(쌍 편집은 옆의 Link L/R이 담당한다).
                          items: selectable.map((index) {
                            final ch = index + 1;
                            return DropdownMenuItem<int>(
                              value: ch,
                              child: Text(
                                channelDisplayName(index, hwChannels),
                                overflow: TextOverflow.ellipsis,
                              ),
                            );
                          }).toList(),
                          onChanged: (val) {
                            if (val != null) {
                              setState(() {
                                _selectedChannel = val;
                                _loadStateForChannel(val);
                              });
                            }
                          },
                        ),
                      ),
                    ),
                  ],
                ),
                const SizedBox(width: 14),

                // 2. Link L/R Checkbox
                Padding(
                  padding: const EdgeInsets.only(bottom: 6),
                  child: InkWell(
                    onTap: () {
                      setState(() {
                        _isStereoLinked = !_isStereoLinked;
                        _saveCurrentState();
                        _sendThrottledUpdate();
                      });
                    },
                    borderRadius: BorderRadius.circular(4),
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        Container(
                          width: 18,
                          height: 18,
                          decoration: BoxDecoration(
                            color: _isStereoLinked ? _activeCyan : _inputBg,
                            borderRadius: BorderRadius.circular(4),
                            border: Border.all(
                              color: _isStereoLinked ? _activeCyan : _inputBorder,
                              width: 1,
                            ),
                          ),
                          child: _isStereoLinked
                              ? const Icon(Icons.check, size: 13, color: Colors.black)
                              : null,
                        ),
                        const SizedBox(width: 6),
                        const Text(
                          'Link L/R',
                          style: TextStyle(
                            color: Colors.white,
                            fontSize: 13,
                            fontWeight: FontWeight.w500,
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
                const SizedBox(width: 14),

                // 2.5 Lock Tuning Toggle
                Padding(
                  padding: const EdgeInsets.only(bottom: 6),
                  child: InkWell(
                    onTap: () {
                      setState(() {
                        _isTuningLocked = !_isTuningLocked;
                        _saveCurrentState();
                      });
                    },
                    borderRadius: BorderRadius.circular(4),
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        Container(
                          width: 18,
                          height: 18,
                          decoration: BoxDecoration(
                            color: _isTuningLocked ? Colors.redAccent : _inputBg,
                            borderRadius: BorderRadius.circular(4),
                            border: Border.all(
                              color: _isTuningLocked ? Colors.redAccent : _inputBorder,
                              width: 1,
                            ),
                          ),
                          child: _isTuningLocked
                              ? const Icon(Icons.lock, size: 12, color: Colors.black)
                              : const Icon(Icons.lock_open, size: 12, color: Colors.white70),
                        ),
                        const SizedBox(width: 6),
                        Text(
                          'Lock Tuning',
                          style: TextStyle(
                            color: _isTuningLocked ? Colors.redAccent : Colors.white70,
                            fontSize: 13,
                            fontWeight: FontWeight.w600,
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
                const SizedBox(width: 18),

                // 3. Phase Invert Toggle Pill
                Padding(
                  padding: const EdgeInsets.only(bottom: 6),
                  child: InkWell(
                    onTap: () {
                      setState(() {
                        _phaseInvert = !_phaseInvert;
                        _saveCurrentState();
                        _sendThrottledUpdate();
                      });
                    },
                    borderRadius: BorderRadius.circular(12),
                    child: Row(
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        AnimatedContainer(
                          duration: const Duration(milliseconds: 180),
                          width: 38,
                          height: 20,
                          padding: const EdgeInsets.all(2),
                          decoration: BoxDecoration(
                            borderRadius: BorderRadius.circular(10),
                            color: _phaseInvert ? _activeCyan : const Color(0xFF2A313D),
                            border: Border.all(
                              color: _phaseInvert ? _activeCyan : const Color(0xFF3F4B5A),
                              width: 1,
                            ),
                          ),
                          alignment: _phaseInvert ? Alignment.centerRight : Alignment.centerLeft,
                          child: Container(
                            width: 14,
                            height: 14,
                            decoration: BoxDecoration(
                              shape: BoxShape.circle,
                              color: _phaseInvert ? Colors.black : Colors.white70,
                            ),
                          ),
                        ),
                        const SizedBox(width: 6),
                        const Text(
                          'Ø Phase (180°)',
                          style: TextStyle(
                            color: Colors.white,
                            fontSize: 13,
                            fontWeight: FontWeight.w500,
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
                const Spacer(),

                // 4. Gain (dB)
                Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    _buildAutoLabel(
                      'Gain (dB)',
                      isAuto: _isValueAuto(gain: true),
                      onRearm: () => _rearmAutoValue(gain: true),
                    ),
                    const SizedBox(height: 6),
                    _buildStepperBox(
                      controller: _gainController,
                      width: 80,
                      height: 36,
                      isSigned: true,
                      onStepUp: () {
                        double current = double.tryParse(_gainController.text) ?? 0.0;
                        double next = (current + 0.5).clamp(-24.0, 24.0);
                        _gainController.text = next.toStringAsFixed(1);
                        _saveCurrentState();
                        _sendThrottledUpdate();
                      },
                      onStepDown: () {
                        double current = double.tryParse(_gainController.text) ?? 0.0;
                        double next = (current - 0.5).clamp(-24.0, 24.0);
                        _gainController.text = next.toStringAsFixed(1);
                        _saveCurrentState();
                        _sendThrottledUpdate();
                      },
                      onChanged: (v) {
                        _saveCurrentState();
                        _sendThrottledUpdate();
                      },
                    ),
                  ],
                ),
                const SizedBox(width: 12),

                // 5. Delay (ms)
                Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    _buildAutoLabel(
                      'Delay (ms)',
                      isAuto: _isValueAuto(gain: false),
                      onRearm: () => _rearmAutoValue(gain: false),
                    ),
                    const SizedBox(height: 6),
                    _buildStepperBox(
                      controller: _delayController,
                      width: 80,
                      height: 36,
                      isSigned: false,
                      onStepUp: () {
                        double current = double.tryParse(_delayController.text) ?? 0.0;
                        double next = (current + 1.0).clamp(0.0, 500.0);
                        _delayController.text = next.toStringAsFixed(1);
                        _saveCurrentState();
                        _sendThrottledUpdate();
                      },
                      onStepDown: () {
                        double current = double.tryParse(_delayController.text) ?? 0.0;
                        double next = (current - 1.0).clamp(0.0, 500.0);
                        _delayController.text = next.toStringAsFixed(1);
                        _saveCurrentState();
                        _sendThrottledUpdate();
                      },
                      onChanged: (v) {
                        _saveCurrentState();
                        _sendThrottledUpdate();
                      },
                    ),
                  ],
                ),
              ],
            ),
            const SizedBox(height: 14),

            // EQ Curve Display
            _buildInteractiveEqCurve(),

            const SizedBox(height: 14),

            // 8 Bands Selection Pills
            Row(
              mainAxisAlignment: MainAxisAlignment.center,
              children: List.generate(8, (i) => _buildBandToggle(i)),
            ),

            const SizedBox(height: 14),

            // Active Band Parameter Controls (4 Cards)
            _buildActiveBandControls(),

            const SizedBox(height: 18),

            // Bottom Buttons
            Row(
              mainAxisAlignment: MainAxisAlignment.end,
              children: [
                TextButton(
                  onPressed: () => Navigator.of(context).pop(),
                  child: const Text(
                    '닫기',
                    style: TextStyle(
                      color: _activeCyan,
                      fontSize: 14,
                      fontWeight: FontWeight.w600,
                    ),
                  ),
                ),
                const SizedBox(width: 12),
                ElevatedButton(
                  style: ElevatedButton.styleFrom(
                    backgroundColor: _activeCyan,
                    foregroundColor: Colors.black,
                    shape: RoundedRectangleBorder(
                      borderRadius: BorderRadius.circular(8),
                    ),
                    padding: const EdgeInsets.symmetric(
                      horizontal: 24,
                      vertical: 12,
                    ),
                    elevation: 0,
                  ),
                  onPressed: () => _applyTuning(silent: false),
                  child: const Text(
                    '적용 (Apply)',
                    style: TextStyle(
                      fontWeight: FontWeight.bold,
                      fontSize: 14,
                    ),
                  ),
                ),
              ],
            ),
          ],
        ),
      ),
      ),
    );
  }

  /// 게인/딜레이가 아직 자동 계산 소유인지.
  bool _isValueAuto({required bool gain}) {
    final t = ref.read(tuningStateProvider.notifier).getTuning(_selectedChannel);
    // 잠그지 않았으면 스피커 위치에서 계속 자동 계산된다.
    return !t.isTuningLocked;
  }

  /// 게인/딜레이를 다시 자동 계산에 맡긴다.
  void _rearmAutoValue({required bool gain}) {
    ref
        .read(tuningStateProvider.notifier)
        .rearmAutoValue(_selectedChannel, gain: gain);
    setState(() => _loadStateForChannel(_selectedChannel));
  }

  /// 라벨 + 자동/수동 상태 칩. 칩을 누르면 다시 자동 계산에 맡긴다.
  ///
  /// 이게 없으면 엔지니어가 값을 한 번 만진 뒤로는 배치 자동 계산으로
  /// 되돌릴 방법이 영영 없다.
  Widget _buildAutoLabel(
    String label, {
    required bool isAuto,
    required VoidCallback onRearm,
  }) {
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        Text(
          label,
          style: const TextStyle(
            color: Colors.white70,
            fontSize: 12,
            fontWeight: FontWeight.w500,
          ),
        ),
        const SizedBox(width: 6),
        Tooltip(
          message: isAuto
              ? '스피커 위치에서 자동 계산 중입니다. 값을 직접 바꾸면 수동으로 바뀝니다.'
              : '수동 값입니다. 눌러서 위치 자동 계산으로 되돌립니다.',
          child: InkWell(
            onTap: isAuto ? null : onRearm,
            borderRadius: BorderRadius.circular(3),
            child: Container(
              padding: const EdgeInsets.symmetric(horizontal: 4, vertical: 1),
              decoration: BoxDecoration(
                borderRadius: BorderRadius.circular(3),
                border: Border.all(
                  color: isAuto ? _activeCyan : Colors.white30,
                  width: 1,
                ),
              ),
              child: Text(
                isAuto ? 'AUTO' : 'MAN',
                style: TextStyle(
                  color: isAuto ? _activeCyan : Colors.white54,
                  fontSize: 8,
                  fontWeight: FontWeight.bold,
                ),
              ),
            ),
          ),
        ),
      ],
    );
  }

  /// 해당 밴드가 아직 스피커 배치 자동 계산 소유인지.
  bool _isBandAuto(int bandIndex) {
    final tuning = ref.read(tuningStateProvider.notifier).getTuning(
          _selectedChannel,
        );
    if (bandIndex < 0 || bandIndex >= tuning.bandAuto.length) return false;
    // 잠그지 않았으면 자동 계산이 이 밴드를 계속 갱신한다.
    return !tuning.isTuningLocked;
  }

  void _showBandContextMenu(BuildContext context, Offset globalPosition, int bandIndex) {
    showMenu(
      context: context,
      position: RelativeRect.fromLTRB(
        globalPosition.dx,
        globalPosition.dy,
        globalPosition.dx,
        globalPosition.dy,
      ),
      color: const Color(0xFF1E2229),
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(6)),
      items: <PopupMenuEntry<dynamic>>[
        PopupMenuItem<dynamic>(
          value: 'toggle',
          child: Text(
            _bandEnabled[bandIndex] ? 'Disable Band' : 'Enable Band',
            style: const TextStyle(color: Colors.white),
          ),
        ),
        // 자동 슬롯(0~4)은 스피커 배치에서 계산된다. 사람이 값을 바꾸면
        // 자동에서 떨어져 나오는데, 여기서 다시 자동에 맡길 수 있게 한다.
        if (bandIndex < kAutoEqSlotCount) ...[
          const PopupMenuDivider(),
          PopupMenuItem<dynamic>(
            value: 'rearm',
            enabled: !_isBandAuto(bandIndex),
            child: Text(
              _isBandAuto(bandIndex)
                  ? '자동 계산 중 (스피커 위치 연동)'
                  : '자동 계산으로 되돌리기',
              style: TextStyle(
                color: _isBandAuto(bandIndex) ? _activeCyan : Colors.white,
              ),
            ),
          ),
        ],
        const PopupMenuDivider(),
        ...EqType.values.map((type) => PopupMenuItem<dynamic>(
              value: type,
              child: Row(
                children: [
                  Icon(
                    _bandTypes[bandIndex] == type ? Icons.check : null,
                    size: 16,
                    color: _activeCyan,
                  ),
                  const SizedBox(width: 8),
                  Text(type.name, style: const TextStyle(color: Colors.white)),
                ],
              ),
            )),
      ],
    ).then((value) {
      if (value != null) {
        setState(() {
          if (value == 'toggle') {
            _bandEnabled[bandIndex] = !_bandEnabled[bandIndex];
          } else if (value == 'rearm') {
            ref
                .read(tuningStateProvider.notifier)
                .rearmAutoBand(_selectedChannel, bandIndex);
            // 무장만 하고 값은 다음 동기화가 채운다. 로컬 EQ 편집 버퍼를
            // 저장된 상태로 되돌려 화면과 어긋나지 않게 한다.
            _loadStateForChannel(_selectedChannel);
            return;
          } else if (value is EqType) {
            _bandTypes[bandIndex] = value;
          }
          _saveCurrentState();
          _sendThrottledUpdate();
        });
      }
    });
  }
}

// --------------------------------------------------------------------------
// Painters
// --------------------------------------------------------------------------

class _EqGridPainter extends CustomPainter {
  final double minFreq;
  final double maxFreq;
  final double renderedMaxDb;

  _EqGridPainter({
    required this.minFreq,
    required this.maxFreq,
    required this.renderedMaxDb,
  });

  @override
  void paint(Canvas canvas, Size size) {
    final minLog = math.log(minFreq);
    final maxLog = math.log(maxFreq);

    double freqToX(double f) {
      f = f.clamp(minFreq, maxFreq);
      return ((math.log(f) - minLog) / (maxLog - minLog)) * size.width;
    }

    double gainToY(double g) {
      g = g.clamp(-renderedMaxDb, renderedMaxDb);
      return (size.height / 2.0) - (g / renderedMaxDb) * (size.height / 2.0);
    }

    final gridPaint = Paint()
      ..color = const Color(0xFF1E2633)
      ..strokeWidth = 1;
    final majorGridPaint = Paint()
      ..color = const Color(0xFF283548)
      ..strokeWidth = 1;
    final zeroLinePaint = Paint()
      ..color = Colors.white.withValues(alpha: 0.4)
      ..strokeWidth = 1.5;

    // Determine grid steps based on current scale mode
    List<double> gainSteps;
    if (renderedMaxDb <= 4.5) {
      gainSteps = [3.0, 2.0, 1.0, 0.0, -1.0, -2.0, -3.0];
    } else if (renderedMaxDb <= 9.0) {
      gainSteps = [6.0, 4.0, 2.0, 0.0, -2.0, -4.0, -6.0];
    } else if (renderedMaxDb <= 18.0) {
      gainSteps = [12.0, 8.0, 4.0, 0.0, -4.0, -8.0, -12.0];
    } else {
      gainSteps = [30.0, 20.0, 10.0, 0.0, -10.0, -20.0, -30.0];
    }

    for (double g in gainSteps) {
      double y = gainToY(g);
      canvas.drawLine(
        Offset(0, y),
        Offset(size.width, y),
        g == 0.0 ? zeroLinePaint : gridPaint,
      );

      // Y-Axis label on the left
      String gText = g == 0.0 ? '0' : (g > 0 ? '+${g.toInt()}' : '${g.toInt()}');
      final textPainter = TextPainter(
        text: TextSpan(
          text: gText,
          style: TextStyle(
            color: g == 0.0 ? const Color(0xFF8EA8C3) : const Color(0xFF55687E),
            fontSize: 9.5,
            fontWeight: FontWeight.w600,
          ),
        ),
        textDirection: TextDirection.ltr,
      );
      textPainter.layout();

      double labelY = (y - textPainter.height / 2).clamp(4.0, size.height - textPainter.height - 4.0);
      textPainter.paint(
        canvas,
        Offset(8, labelY),
      );
    }

    // Vertical lines (Freq)
    final freqs = [
      20.0,
      50.0,
      100.0,
      200.0,
      500.0,
      1000.0,
      2000.0,
      5000.0,
      10000.0,
      20000.0,
    ];
    for (double f in freqs) {
      double x = freqToX(f);
      bool isMajor = f == 100.0 || f == 1000.0 || f == 10000.0;
      canvas.drawLine(
        Offset(x, 0),
        Offset(x, size.height),
        isMajor ? majorGridPaint : gridPaint,
      );

      // Skip '20' label to avoid overlapping with bottom-left gain label
      if (f == 20.0) continue;

      String fText = f >= 1000.0
          ? '${(f / 1000).toStringAsFixed(f % 1000 == 0 ? 0 : 1)}k'
          : '${f.toInt()}';
      final textPainter = TextPainter(
        text: TextSpan(
          text: fText,
          style: TextStyle(
            color: isMajor ? const Color(0xFF8EA8C3) : const Color(0xFF55687E),
            fontSize: 9.5,
            fontWeight: FontWeight.w600,
          ),
        ),
        textDirection: TextDirection.ltr,
      );
      textPainter.layout();

      double labelX = (x - textPainter.width / 2).clamp(4.0, size.width - textPainter.width - 6.0);
      textPainter.paint(
        canvas,
        Offset(labelX, size.height - textPainter.height - 4),
      );
    }
  }

  @override
  bool shouldRepaint(covariant _EqGridPainter oldDelegate) =>
      oldDelegate.renderedMaxDb != renderedMaxDb;
}

class _EqCurvePainter extends CustomPainter {
  final int activeBandIndex;
  final int hoverIndex;
  final bool isDragging;
  final List<bool> bandEnabled;
  final List<EqType> bandTypes;
  final List<int> bandSlopes;
  final List<double> freqs;
  final List<double> gains;
  final List<double> qs;
  final double minFreq;
  final double maxFreq;
  final double renderedMaxDb;
  final List<Color> bandColors;

  _EqCurvePainter({
    required this.activeBandIndex,
    required this.hoverIndex,
    required this.isDragging,
    required this.bandEnabled,
    required this.bandTypes,
    required this.bandSlopes,
    required this.freqs,
    required this.gains,
    required this.qs,
    required this.minFreq,
    required this.maxFreq,
    required this.renderedMaxDb,
    required this.bandColors,
  });

  @override
  void paint(Canvas canvas, Size size) {
    final minLog = math.log(minFreq);
    final maxLog = math.log(maxFreq);

    double freqToX(double f) {
      f = f.clamp(minFreq, maxFreq);
      return ((math.log(f) - minLog) / (maxLog - minLog)) * size.width;
    }

    double gainToY(double g) {
      g = g.clamp(-renderedMaxDb, renderedMaxDb);
      return (size.height / 2.0) - (g / renderedMaxDb) * (size.height / 2.0);
    }

    // Function to calculate single band response in dB
    double calculateSingleBandDb(int b, double f, double omega) {
      double bandF = freqs[b].clamp(minFreq, maxFreq);
      double bandG = gains[b];
      double bandQ = math.max(0.025, qs[b]);
      double w0 = 2.0 * math.pi * bandF / 48000.0;
      double alpha = math.sin(w0) / (2.0 * bandQ);
      double A = math.pow(10.0, bandG / 40.0).toDouble();

      // 로우컷/하이컷은 DSP와 같은 Butterworth 연결 응답으로 그린다.
      // 예전에는 2차 응답에 slope/12를 곱하고 밴드 게인까지 더해 그렸는데,
      // DSP는 컷 필터에 게인을 쓰지 않아 화면과 소리가 달랐다.
      if (bandTypes[b] == EqType.lowCut || bandTypes[b] == EqType.highCut) {
        return cutFilterMagnitudeDb(
          lowCut: bandTypes[b] == EqType.lowCut,
          cutoffHz: bandF,
          q: bandQ,
          slopeDbPerOct: bandSlopes.length > b ? bandSlopes[b] : 12,
          frequencyHz: f,
          sampleRate: 48000.0,
        );
      }

      double b0 = 1.0, b1 = 0.0, b2 = 0.0;
      double a0 = 1.0, a1 = 0.0, a2 = 0.0;

      switch (bandTypes[b]) {
        case EqType.bell:
          b0 = 1.0 + alpha * A;
          b1 = -2.0 * math.cos(w0);
          b2 = 1.0 - alpha * A;
          a0 = 1.0 + alpha / A;
          a1 = -2.0 * math.cos(w0);
          a2 = 1.0 - alpha / A;
          break;
        case EqType.lowCut:
          b0 = (1.0 + math.cos(w0)) / 2.0;
          b1 = -(1.0 + math.cos(w0));
          b2 = (1.0 + math.cos(w0)) / 2.0;
          a0 = 1.0 + alpha;
          a1 = -2.0 * math.cos(w0);
          a2 = 1.0 - alpha;
          break;
        case EqType.highCut:
          b0 = (1.0 - math.cos(w0)) / 2.0;
          b1 = 1.0 - math.cos(w0);
          b2 = (1.0 - math.cos(w0)) / 2.0;
          a0 = 1.0 + alpha;
          a1 = -2.0 * math.cos(w0);
          a2 = 1.0 - alpha;
          break;
        case EqType.lowShelf:
          b0 = A * ((A + 1.0) - (A - 1.0) * math.cos(w0) + 2.0 * math.sqrt(A) * alpha);
          b1 = 2.0 * A * ((A - 1.0) - (A + 1.0) * math.cos(w0));
          b2 = A * ((A + 1.0) - (A - 1.0) * math.cos(w0) - 2.0 * math.sqrt(A) * alpha);
          a0 = (A + 1.0) + (A - 1.0) * math.cos(w0) + 2.0 * math.sqrt(A) * alpha;
          a1 = -2.0 * ((A - 1.0) + (A + 1.0) * math.cos(w0));
          a2 = (A + 1.0) + (A - 1.0) * math.cos(w0) - 2.0 * math.sqrt(A) * alpha;
          break;
        case EqType.highShelf:
          b0 = A * ((A + 1.0) + (A - 1.0) * math.cos(w0) + 2.0 * math.sqrt(A) * alpha);
          b1 = -2.0 * A * ((A - 1.0) + (A + 1.0) * math.cos(w0));
          b2 = A * ((A + 1.0) - (A - 1.0) * math.cos(w0) - 2.0 * math.sqrt(A) * alpha);
          a0 = (A + 1.0) - (A - 1.0) * math.cos(w0) + 2.0 * math.sqrt(A) * alpha;
          a1 = 2.0 * ((A - 1.0) - (A + 1.0) * math.cos(w0));
          a2 = (A + 1.0) - (A - 1.0) * math.cos(w0) - 2.0 * math.sqrt(A) * alpha;
          break;
        case EqType.notch:
          b0 = 1.0;
          b1 = -2.0 * math.cos(w0);
          b2 = 1.0;
          a0 = 1.0 + alpha;
          a1 = -2.0 * math.cos(w0);
          a2 = 1.0 - alpha;
          break;
      }

      double nb0 = b0 / a0;
      double nb1 = b1 / a0;
      double nb2 = b2 / a0;
      double na1 = a1 / a0;
      double na2 = a2 / a0;

      double cosW = math.cos(omega);
      double cos2W = math.cos(2.0 * omega);
      double sinW = math.sin(omega);
      double sin2W = math.sin(2.0 * omega);

      double numReal = nb0 + nb1 * cosW + nb2 * cos2W;
      double numImag = nb1 * sinW + nb2 * sin2W;
      double denReal = 1.0 + na1 * cosW + na2 * cos2W;
      double denImag = na1 * sinW + na2 * sin2W;

      double numSq = numReal * numReal + numImag * numImag;
      double denSq = denReal * denReal + denImag * denImag;

      if (denSq > 0.0) {
        double magSq = numSq / denSq;
        if (magSq > 0.0) {
          double magDb = 10.0 * (math.log(magSq) / math.ln10);
          return magDb;
        }
      }
      return 0.0;
    }

    int resolution = 400;
    List<Offset> compositePoints = [];

    for (int i = 0; i <= resolution; i++) {
      double x = (i / resolution) * size.width;
      double t = i / resolution;
      double f = math.exp(minLog + t * (maxLog - minLog));
      double omega = 2.0 * math.pi * f / 48000.0;

      double totalDb = 0.0;

      for (int b = 0; b < 8; b++) {
        if (!bandEnabled[b]) continue;
        double singleDb = calculateSingleBandDb(b, f, omega);
        totalDb += singleDb;
      }
      compositePoints.add(Offset(x, gainToY(totalDb.clamp(-renderedMaxDb, renderedMaxDb))));
    }

    // 1. Draw Master Shaded Filter Fill (Bounded precisely by the Composite Curve and 0 dB Baseline)
    if (compositePoints.isNotEmpty) {
      Path fillPath = Path();
      fillPath.moveTo(0, gainToY(0.0));
      for (var p in compositePoints) {
        fillPath.lineTo(p.dx, p.dy);
      }
      fillPath.lineTo(size.width, gainToY(0.0));
      fillPath.close();

      // Soft spectral horizontal gradient under the entire EQ curve
      final masterFillPaint = Paint()
        ..shader = ui.Gradient.linear(
          const Offset(0, 0),
          Offset(size.width, 0),
          bandColors.map((c) => c.withValues(alpha: 0.14)).toList(),
          List.generate(8, (i) => i / 7.0),
        )
        ..style = PaintingStyle.fill;
      canvas.drawPath(fillPath, masterFillPaint);

      // Active Band Focus Glow (Clipped strictly inside the white curve area)
      if (activeBandIndex != -1 && bandEnabled[activeBandIndex]) {
        double activeX = freqToX(freqs[activeBandIndex]);
        double bandQ = math.max(0.025, qs[activeBandIndex]);
        double bandWidthPx = (size.width / 2.5) / math.sqrt(bandQ);

        canvas.save();
        canvas.clipPath(fillPath);
        final activeGlowPaint = Paint()
          ..shader = ui.Gradient.radial(
            Offset(
              activeX,
              gainToY(gains[activeBandIndex]),
            ),
            bandWidthPx.clamp(60.0, size.width),
            [
              bandColors[activeBandIndex].withValues(alpha: 0.35),
              bandColors[activeBandIndex].withValues(alpha: 0.0),
            ],
          );
        canvas.drawRect(Rect.fromLTWH(0, 0, size.width, size.height), activeGlowPaint);
        canvas.restore();
      }
    }

    // 2. Draw Composite EQ Curve (Pure Solid White Stroke)
    if (compositePoints.isNotEmpty) {
      Path curvePath = Path();
      curvePath.moveTo(compositePoints.first.dx, compositePoints.first.dy);
      for (int i = 1; i < compositePoints.length; i++) {
        curvePath.lineTo(compositePoints[i].dx, compositePoints[i].dy);
      }

      final curvePaint = Paint()
        ..color = Colors.white
        ..strokeWidth = 2.4
        ..style = PaintingStyle.stroke
        ..strokeCap = StrokeCap.round
        ..strokeJoin = StrokeJoin.round
        ..isAntiAlias = true;
      canvas.drawPath(curvePath, curvePaint);
    }

    // 3. Draw 8 Band Nodes with unique colors and parameter boxes
    for (int b = 0; b < 8; b++) {
      if (!bandEnabled[b]) continue;

      bool isActive = b == activeBandIndex;
      bool isHovered = b == hoverIndex;
      double px = freqToX(freqs[b]);
      double py = gainToY(gains[b]);
      Color nodeColor = bandColors[b];

      // Clean outer white ring for active node
      if (isActive) {
        canvas.drawCircle(
          Offset(px, py),
          12.0,
          Paint()
            ..color = Colors.white
            ..strokeWidth = 2.0
            ..style = PaintingStyle.stroke,
        );
      }

      // Main Node Circle
      canvas.drawCircle(
        Offset(px, py),
        isActive ? 10.0 : 8.5,
        Paint()
          ..color = nodeColor
          ..style = PaintingStyle.fill,
      );

      // Node Number inside circle
      final numPainter = TextPainter(
        text: TextSpan(
          text: '${b + 1}',
          style: const TextStyle(
            color: Colors.white,
            fontSize: 10,
            fontWeight: FontWeight.bold,
            height: 1.0,
          ),
        ),
        textDirection: TextDirection.ltr,
      );
      numPainter.layout();
      numPainter.paint(
        canvas,
        Offset(px - numPainter.width / 2, py - numPainter.height / 2),
      );

      // Parameter readout box above/below active or hovered node
      if (isActive || isHovered) {
        String topText = freqs[b] >= 1000.0
            ? '${(freqs[b] / 1000).toStringAsFixed(1)} kHz'
            : '${freqs[b].toStringAsFixed(1)} Hz';
        String bottomText = '${gains[b] >= 0 ? '+' : ''}${gains[b].toStringAsFixed(1)} dB';

        final boxTextPainter = TextPainter(
          text: TextSpan(
            children: [
              TextSpan(
                text: '$topText\n',
                style: TextStyle(
                  color: nodeColor,
                  fontSize: 10,
                  fontWeight: FontWeight.bold,
                  height: 1.2,
                ),
              ),
              TextSpan(
                text: bottomText,
                style: TextStyle(
                  color: nodeColor,
                  fontSize: 10,
                  fontWeight: FontWeight.bold,
                  height: 1.2,
                ),
              ),
            ],
          ),
          textAlign: TextAlign.center,
          textDirection: TextDirection.ltr,
        );
        boxTextPainter.layout();

        double padH = 6.0;
        double padV = 4.0;
        double bWidth = boxTextPainter.width + padH * 2;
        double bHeight = boxTextPainter.height + padV * 2;

        double bx = (px - bWidth / 2).clamp(4.0, size.width - bWidth - 4.0);
        double by = py - bHeight - 16.0;
        if (by < 4.0) by = py + 16.0;

        final badgeRect = RRect.fromRectAndRadius(
          Rect.fromLTWH(bx, by, bWidth, bHeight),
          const Radius.circular(4),
        );

        canvas.drawRRect(
          badgeRect,
          Paint()..color = const Color(0xEE141922),
        );
        canvas.drawRRect(
          badgeRect,
          Paint()
            ..color = nodeColor.withValues(alpha: 0.8)
            ..strokeWidth = 1
            ..style = PaintingStyle.stroke,
        );

        boxTextPainter.paint(canvas, Offset(bx + padH, by + padV));
      }
    }
  }

  @override
  bool shouldRepaint(covariant _EqCurvePainter oldDelegate) => true;
}

// ---------------------------------------------------------------------------
// Ableton Live EQ Eight Style Rotary Knob Widget
// ---------------------------------------------------------------------------
class _AbletonKnob extends StatefulWidget {
  final String title;
  final String minLabel;
  final String maxLabel;
  final double value;
  final double min;
  final double max;
  final bool isLogarithmic;
  final bool isBipolar;
  final Color activeColor;
  final bool isEnabled;
  final ValueChanged<double> onChanged;
  final VoidCallback? onEditingComplete;

  const _AbletonKnob({
    required this.title,
    required this.minLabel,
    required this.maxLabel,
    required this.value,
    required this.min,
    required this.max,
    this.isLogarithmic = false,
    this.isBipolar = false,
    required this.activeColor,
    this.isEnabled = true,
    required this.onChanged,
    this.onEditingComplete,
  });

  @override
  State<_AbletonKnob> createState() => _AbletonKnobState();
}

class _AbletonKnobState extends State<_AbletonKnob> {
  bool _isHovered = false;
  bool _isEditing = false;
  late TextEditingController _textController;
  late FocusNode _focusNode;

  @override
  void initState() {
    super.initState();
    _textController = TextEditingController(text: _formatEditValue(widget.value));
    _focusNode = FocusNode();
    _focusNode.addListener(() {
      if (!_focusNode.hasFocus && _isEditing) {
        _commitText();
      }
    });
  }

  @override
  void didUpdateWidget(_AbletonKnob oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (!_isEditing && oldWidget.value != widget.value) {
      _textController.text = _formatEditValue(widget.value);
    }
  }

  @override
  void dispose() {
    _textController.dispose();
    _focusNode.dispose();
    super.dispose();
  }

  String _formatEditValue(double v) {
    final String t = widget.title.toUpperCase();
    if (t == 'FREQ') {
      return v >= 1000.0 ? (v / 1000.0).toStringAsFixed(1) : v.toStringAsFixed(0);
    } else if (t == 'GAIN') {
      return (v >= 0 ? '+' : '') + v.toStringAsFixed(1);
    } else {
      return v.toStringAsFixed(3);
    }
  }

  String _formatDisplayValue(double v) {
    final String t = widget.title.toUpperCase();
    if (t == 'FREQ') {
      if (v >= 1000.0) {
        if (v % 1000 == 0) {
          final int intVal = v.toInt();
          return '${intVal.toString().replaceAllMapped(RegExp(r'(\d{1,3})(?=(\d{3})+(?!\d))'), (m) => '${m[1]},')} Hz';
        } else {
          return '${(v / 1000.0).toStringAsFixed(1)} kHz';
        }
      } else {
        return '${v.toStringAsFixed(0)} Hz';
      }
    } else if (t == 'GAIN') {
      if (!widget.isEnabled) return '0.0 dB';
      return '${v >= 0 ? '+' : ''}${v.toStringAsFixed(1)} dB';
    } else {
      return v.toStringAsFixed(3);
    }
  }

  void _commitText() {
    setState(() {
      _isEditing = false;
    });
    String raw = _textController.text.trim();
    bool isKilo = raw.toLowerCase().endsWith('k') || raw.toLowerCase().contains('khz');
    String clean = raw.replaceAll(RegExp(r'[^\d.-]'), '');
    double? parsed = double.tryParse(clean);
    if (parsed != null) {
      if (widget.title.toUpperCase() == 'FREQ') {
        if (isKilo || (parsed > 0 && parsed <= 30.0)) {
          parsed *= 1000.0;
        }
      }
      double clamped = parsed.clamp(widget.min, widget.max);
      widget.onChanged(clamped);
      widget.onEditingComplete?.call();
    }
  }

  double _valueToNorm(double val) {
    if (widget.isLogarithmic) {
      final double logMin = math.log(math.max(1e-6, widget.min));
      final double logMax = math.log(widget.max);
      final double logVal = math.log(val.clamp(widget.min, widget.max));
      return ((logVal - logMin) / (logMax - logMin)).clamp(0.0, 1.0);
    } else {
      return ((val - widget.min) / (widget.max - widget.min)).clamp(0.0, 1.0);
    }
  }

  double _normToValue(double norm) {
    final double clamped = norm.clamp(0.0, 1.0);
    if (widget.isLogarithmic) {
      final double logMin = math.log(math.max(1e-6, widget.min));
      final double logMax = math.log(widget.max);
      return math.exp(logMin + clamped * (logMax - logMin)).clamp(widget.min, widget.max);
    } else {
      return (widget.min + clamped * (widget.max - widget.min)).clamp(widget.min, widget.max);
    }
  }

  void _handleDrag(DragUpdateDetails details) {
    final double currentNorm = _valueToNorm(widget.value);
    final bool isShift = HardwareKeyboard.instance.isShiftPressed;
    final double sensitivity = isShift ? 0.0006 : 0.006;
    final double delta = -details.delta.dy * sensitivity;
    final double newNorm = (currentNorm + delta).clamp(0.0, 1.0);
    final double newVal = _normToValue(newNorm);
    widget.onChanged(newVal);
  }

  void _handleScroll(PointerScrollEvent event) {
    final double currentNorm = _valueToNorm(widget.value);
    final bool isShift = HardwareKeyboard.instance.isShiftPressed;
    final double step = isShift ? 0.003 : 0.025;
    final double delta = event.scrollDelta.dy < 0 ? step : -step;
    final double newNorm = (currentNorm + delta).clamp(0.0, 1.0);
    final double newVal = _normToValue(newNorm);
    widget.onChanged(newVal);
    widget.onEditingComplete?.call();
  }

  @override
  Widget build(BuildContext context) {
    final double norm = _valueToNorm(widget.value);

    return Opacity(
      opacity: widget.isEnabled ? 1.0 : 0.45,
      child: MouseRegion(
        onEnter: (_) => setState(() => _isHovered = true),
        onExit: (_) => setState(() => _isHovered = false),
        child: Listener(
          onPointerSignal: (event) {
            if (widget.isEnabled && event is PointerScrollEvent) {
              _handleScroll(event);
            }
          },
          child: GestureDetector(
            onVerticalDragUpdate: widget.isEnabled ? _handleDrag : null,
            onVerticalDragEnd: (_) => widget.onEditingComplete?.call(),
            onDoubleTap: widget.isEnabled
                ? () {
                    setState(() {
                      _isEditing = true;
                      _textController.text = _formatEditValue(widget.value);
                      _textController.selection = TextSelection(
                        baseOffset: 0,
                        extentOffset: _textController.text.length,
                      );
                    });
                    Future.delayed(const Duration(milliseconds: 50), () {
                      if (mounted) _focusNode.requestFocus();
                    });
                  }
                : null,
            child: SizedBox(
              width: 84.0, // 각 노브 영역의 고정 너비 (옆 노브와 절대 겹치지 않음)
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.center,
                children: [
                  // 1. 로터리 노브 본체 (44x44) & Hover Tooltip
                  Stack(
                    alignment: Alignment.center,
                    clipBehavior: Clip.none,
                    children: [
                      SizedBox(
                        width: 44,
                        height: 44,
                        child: CustomPaint(
                          painter: _AbletonKnobPainter(
                            norm: norm,
                            isBipolar: widget.isBipolar,
                            isQKnob: widget.title.toUpperCase() == 'Q',
                            activeColor: widget.activeColor,
                            isHovered: _isHovered && widget.isEnabled,
                          ),
                        ),
                      ),
                      if (_isHovered && !_isEditing && widget.isEnabled)
                        Positioned(
                          top: -22,
                          child: Container(
                            padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
                            decoration: BoxDecoration(
                              color: const Color(0xFF151921),
                              borderRadius: BorderRadius.circular(4),
                              border: Border.all(
                                color: widget.activeColor.withValues(alpha: 0.8),
                                width: 1,
                              ),
                              boxShadow: [
                                BoxShadow(
                                  color: Colors.black.withValues(alpha: 0.6),
                                  blurRadius: 4,
                                  offset: const Offset(0, 2),
                                ),
                              ],
                            ),
                            child: Text(
                              _formatDisplayValue(widget.value),
                              style: TextStyle(
                                color: widget.activeColor,
                                fontSize: 10,
                                fontWeight: FontWeight.bold,
                              ),
                            ),
                          ),
                        ),
                    ],
                  ),
                  const SizedBox(height: 4),

                  // 2. 노브 바로 아래 좌/우 최소/최대값 (격리된 노브 컬럼 내 여유 있는 너비)
                  SizedBox(
                    width: 72.0,
                    child: Row(
                      mainAxisAlignment: MainAxisAlignment.spaceBetween,
                      children: [
                        Text(
                          widget.minLabel,
                          style: const TextStyle(fontSize: 9, color: Colors.white38),
                        ),
                        Text(
                          widget.maxLabel,
                          style: const TextStyle(fontSize: 9, color: Colors.white38),
                        ),
                      ],
                    ),
                  ),
                  const SizedBox(height: 4),

                  // 3. 현재 실시간 값 뱃지 (더블클릭 시 키보드 입력 가능)
                  _isEditing
                      ? SizedBox(
                          height: 20,
                          width: 68,
                          child: TextField(
                            controller: _textController,
                            focusNode: _focusNode,
                            textAlign: TextAlign.center,
                            style: const TextStyle(
                              color: Colors.white,
                              fontSize: 10,
                              fontWeight: FontWeight.bold,
                            ),
                            decoration: InputDecoration(
                              isDense: true,
                              contentPadding: const EdgeInsets.symmetric(horizontal: 4, vertical: 1),
                              filled: true,
                              fillColor: const Color(0xFF10141C),
                              border: OutlineInputBorder(
                                borderRadius: BorderRadius.circular(4),
                                borderSide: BorderSide(color: widget.activeColor, width: 1.2),
                              ),
                              focusedBorder: OutlineInputBorder(
                                borderRadius: BorderRadius.circular(4),
                                borderSide: BorderSide(color: widget.activeColor, width: 1.5),
                              ),
                            ),
                            onSubmitted: (_) => _commitText(),
                          ),
                        )
                      : GestureDetector(
                          onDoubleTap: widget.isEnabled
                              ? () {
                                  setState(() {
                                    _isEditing = true;
                                    _textController.text = _formatEditValue(widget.value);
                                    _textController.selection = TextSelection(
                                      baseOffset: 0,
                                      extentOffset: _textController.text.length,
                                    );
                                  });
                                  Future.delayed(const Duration(milliseconds: 50), () {
                                    if (mounted) _focusNode.requestFocus();
                                  });
                                }
                              : null,
                          child: Container(
                            padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
                            decoration: BoxDecoration(
                              color: Colors.black45,
                              borderRadius: BorderRadius.circular(4),
                              border: Border.all(
                                color: _isHovered && widget.isEnabled
                                    ? widget.activeColor.withValues(alpha: 0.7)
                                    : Colors.white12,
                                width: 1,
                              ),
                            ),
                            child: Text(
                              _formatDisplayValue(widget.value),
                              style: const TextStyle(
                                fontSize: 10,
                                fontWeight: FontWeight.bold,
                                color: Colors.white,
                              ),
                            ),
                          ),
                        ),
                  const SizedBox(height: 2),

                  // 4. 최하단 메인 라벨
                  Text(
                    widget.title,
                    style: const TextStyle(
                      fontSize: 11,
                      fontWeight: FontWeight.bold,
                      color: Colors.white,
                      letterSpacing: 0.5,
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class _AbletonKnobPainter extends CustomPainter {
  final double norm;
  final bool isBipolar;
  final bool isQKnob;
  final Color activeColor;
  final bool isHovered;

  _AbletonKnobPainter({
    required this.norm,
    required this.isBipolar,
    this.isQKnob = false,
    required this.activeColor,
    required this.isHovered,
  });

  @override
  void paint(Canvas canvas, Size size) {
    final center = Offset(size.width / 2, size.height / 2);
    final outerRadius = size.width / 2 - 2.0;
    final knobRadius = outerRadius - 4.5;

    // Track arc: 0.75 * pi (135 deg / 7:30) to 2.25 * pi (45 deg / 4:30), total span 1.5 * pi (270 deg)
    const double startAngle = 0.75 * math.pi;
    const double totalSweep = 1.5 * math.pi;

    // Background track arc
    final trackPaint = Paint()
      ..color = const Color(0xFF28313F)
      ..style = PaintingStyle.stroke
      ..strokeWidth = 2.5
      ..strokeCap = StrokeCap.round;

    final arcRect = Rect.fromCircle(center: center, radius: outerRadius);
    canvas.drawArc(arcRect, startAngle, totalSweep, false, trackPaint);

    // Active track arc
    final activePaint = Paint()
      ..color = activeColor
      ..style = PaintingStyle.stroke
      ..strokeWidth = 2.5
      ..strokeCap = StrokeCap.round;

    if (!isBipolar) {
      final sweep = (norm * totalSweep).clamp(0.001, totalSweep);
      canvas.drawArc(arcRect, startAngle, sweep, false, activePaint);
    } else {
      // 0 dB is at 12 o'clock (1.5 * pi)
      const double centerAngle = 1.5 * math.pi;
      final sweep = (norm - 0.5) * totalSweep;
      if (sweep.abs() > 0.001) {
        canvas.drawArc(arcRect, centerAngle, sweep, false, activePaint);
      }
    }

    // Tick marker at 12 o'clock for Bipolar (0 dB) or Q (1.0)
    if (isBipolar || isQKnob) {
      final tickTop = center + const Offset(0, -1) * outerRadius;
      final tickBottom = center + const Offset(0, -1) * (outerRadius - 3.0);
      canvas.drawLine(
        tickTop,
        tickBottom,
        Paint()
          ..color = Colors.white54
          ..strokeWidth = 1.5,
      );
    }

    // Dial circle body
    final dialFill = Paint()
      ..shader = RadialGradient(
        colors: isHovered
            ? [const Color(0xFF333B4A), const Color(0xFF1E242E)]
            : [const Color(0xFF282F3B), const Color(0xFF181D25)],
        center: const Alignment(-0.2, -0.2),
      ).createShader(Rect.fromCircle(center: center, radius: knobRadius));

    canvas.drawCircle(center, knobRadius, dialFill);

    final dialBorder = Paint()
      ..color = isHovered ? const Color(0xFF55647C) : const Color(0xFF3A4555)
      ..style = PaintingStyle.stroke
      ..strokeWidth = 1.2;
    canvas.drawCircle(center, knobRadius, dialBorder);

    // Pointer line
    final currentAngle = startAngle + norm * totalSweep;
    final innerP = center + Offset(math.cos(currentAngle), math.sin(currentAngle)) * (knobRadius * 0.25);
    final outerP = center + Offset(math.cos(currentAngle), math.sin(currentAngle)) * (knobRadius - 2.0);

    final pointerPaint = Paint()
      ..color = Colors.white
      ..style = PaintingStyle.stroke
      ..strokeWidth = 2.0
      ..strokeCap = StrokeCap.round;

    canvas.drawLine(innerP, outerP, pointerPaint);
  }

  @override
  bool shouldRepaint(covariant _AbletonKnobPainter oldDelegate) {
    return oldDelegate.norm != norm ||
        oldDelegate.isBipolar != isBipolar ||
        oldDelegate.isQKnob != isQKnob ||
        oldDelegate.activeColor != activeColor ||
        oldDelegate.isHovered != isHovered;
  }
}
