//! 오디오 콜백이 넘긴 것을 오디오 밖에서 버리는 정리 스레드(명령 채널 고정 크기 설계 5.5).
//!
//! 받는 쪽이 `recv()`로 잠들어 기다리면, 콜백의 `try_send`가 그 스레드를 깨우려고 crossbeam 큐 안의 잠금을 잡는다
//! (`SyncWaker::notify`, 3법칙 2). 그래서 잠들지 않고 짧게 쉬며 확인한다 — 받는 쪽이 등록되지 않으니 보낼 때 잠금이 없다.
use crossbeam_channel::{Receiver, TryRecvError};
use std::time::Duration;

/// 비었을 때 쉬는 시간. 정리가 그만큼 늦어질 뿐이다(큐 칸이 넉넉하다).
pub const GC_POLL_INTERVAL: Duration = Duration::from_millis(10);

/// `rx`에 온 것을 하나씩 `on_item`에 넘기는 스레드를 띄운다. 보내는 쪽이 모두 사라지면 끝난다.
pub fn spawn_gc_thread<T: Send + 'static>(
    rx: Receiver<T>,
    mut on_item: impl FnMut(T) + Send + 'static,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || loop {
        match rx.try_recv() {
            Ok(item) => on_item(item),
            Err(TryRecvError::Empty) => std::thread::sleep(GC_POLL_INTERVAL),
            Err(TryRecvError::Disconnected) => break,
        }
    })
}
