//! 정리 스레드는 잠들어 기다리지 않고 짧게 쉬며 큐를 확인한다(명령 채널 고정 크기 설계 5.5). 잠든 받는 쪽이 있으면
//! 오디오 콜백의 `try_send`가 그 스레드를 깨우려고 큐 안의 잠금을 잡는다. 잠금이 없다는 것은 시험으로 잴 수 없어
//! 여기서는 정리가 계속 되는 것과 보내는 쪽이 사라지면 끝나는 것을 본다.
use rust_lib_atmos_mixer_pro::audio::gc::{spawn_gc_thread, GC_POLL_INTERVAL};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn wait_until(limit: Duration, mut cond: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + limit;
    while Instant::now() < deadline {
        if cond() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    cond()
}

#[test]
fn 정리_간격은_10ms다() {
    assert_eq!(GC_POLL_INTERVAL, Duration::from_millis(10));
}

#[test]
fn 정리_스레드는_보낸_것을_100ms_안에_처리한다() {
    let (tx, rx) = crossbeam_channel::bounded::<u32>(16);
    let seen = Arc::new(AtomicU32::new(0));
    let s = seen.clone();
    let _h = spawn_gc_thread(rx, move |v| {
        s.fetch_add(v, Ordering::SeqCst);
    });
    tx.try_send(3).unwrap();
    tx.try_send(4).unwrap();
    assert!(wait_until(Duration::from_millis(100), || seen.load(Ordering::SeqCst) == 7), "정리가 100ms 안에 끝나지 않았다");
    // 한참 비었다가 다시 보내도 처리한다(잠들어 기다리지 않고 계속 확인).
    std::thread::sleep(Duration::from_millis(50));
    tx.try_send(5).unwrap();
    assert!(wait_until(Duration::from_millis(100), || seen.load(Ordering::SeqCst) == 12));
}

#[test]
fn 보내는_쪽이_모두_사라지면_정리_스레드가_끝난다() {
    let (tx, rx) = crossbeam_channel::bounded::<u32>(16);
    let h = spawn_gc_thread(rx, |_| {});
    drop(tx);
    assert!(wait_until(Duration::from_millis(100), || h.is_finished()), "보내는 쪽이 없는데 정리 스레드가 끝나지 않았다");
}
