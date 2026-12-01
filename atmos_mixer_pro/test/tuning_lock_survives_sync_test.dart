import 'package:flutter_test/flutter_test.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:atmos_mixer_pro/features/settings/widgets/tuning_modal.dart';
import 'package:atmos_mixer_pro/src/rust/common/config.dart';

const row = ChannelSetting(
  enabled: true,
  customName: '',
  delayMs: 0.0,
  eqBands: [],
  phaseInvert: false,
  gainDb: 0.0,
);

AppConfig configWith(Map<int, ChannelSetting> mono) => AppConfig(
      oscPort: 8000,
      bufferSize: 256,
      themeStartOscAddress: '',
      systemResetOscAddress: '',
      monoConfigs: mono,
      stereoConfigs: const {},
      multiConfigs: const {},
      rooms: [],
      roomZones: [],
      isExhibitionMode: false,
      masterHeadroomDb: 0.0,
      peakLimiterEnabled: true,
      globalReverbMix: 0.0,
      globalReverbDecay: 1.0,
      outputRoutingMode: OutputRoutingMode.trackMapping,
    );

/// 튜닝 잠금(Lock Tuning)은 config 동기화로 풀리지 않는다(2026-12-01 현장: 잠그고 저장해도 앱을 다시 켜면 잠금이
/// 풀리고, 풀린 채널을 자동 계산이 덮어 EQ·게인이 되돌아갔다). 동기화는 앱을 켤 때와 설정이 바뀔 때마다 돈다.
void main() {
  setUp(() {
    TestWidgetsFlutterBinding.ensureInitialized();
    SharedPreferences.setMockInitialValues({});
  });

  test('config 동기화 뒤에도 튜닝 잠금이 남는다', () async {
    final container = ProviderContainer();
    addTearDown(container.dispose);
    final notifier = container.read(tuningStateProvider.notifier);
    await notifier.ensureLoaded();

    notifier.syncFromBackendConfig(configWith({1: row}));
    notifier.saveTuning(1, notifier.getTuning(1).copyWith(isTuningLocked: true, gainDb: 10.0, gainAuto: false));
    expect(notifier.getTuning(1).isTuningLocked, isTrue);

    notifier.syncFromBackendConfig(configWith({1: const ChannelSetting(enabled: true, customName: '', delayMs: 0.0, eqBands: [], phaseInvert: false, gainDb: 10.0)}));
    expect(notifier.getTuning(1).isTuningLocked, isTrue, reason: '동기화가 튜닝 잠금을 풀었다');
    expect(notifier.getTuning(1).gainDb, 10.0);
  });
}
