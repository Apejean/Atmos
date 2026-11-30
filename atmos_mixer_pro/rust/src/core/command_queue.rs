//! 오디오 콜백으로 가는 명령 큐(설계 `docs/superpowers/specs/2026-11-30-fixed-size-command-channel-design.md`).
//!
//! 고정 크기로 미리 잡은 crossbeam 큐다. 크기 제한 없는 큐는 명령 31개짜리 블록을 이어 붙이고, 꺼내는 쪽(오디오
//! 콜백)이 다 읽은 블록을 해제했다(3법칙 1). 보내는 쪽은 절대 기다리지 않는다(`try_send`만) — 기다리는 보내는 쪽이
//! 있으면 콜백의 `try_recv`가 깨우려고 큐 안의 잠금을 잡는다.
//!
//! 넣기 규칙(설계 5.2): 명령을 상태·위치·사건 세 등급으로 나눈다. 끝 `reserve`칸은 사건(재생·정지 등) 전용이라 상태
//! 명령이 몰려도 재생·정지는 들어간다. 위치 명령은 엔진이 돌 때만 넣는다(엔진이 멈춘 동안 OSC 트래킹이 칸을 채우지
//! 않게). 가득 차면 상태·위치는 버리고 사건은 거절한다.
use crate::common::commands::AudioCommand;
use crossbeam_channel::{Receiver, Sender};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// 명령 큐 칸 수(설계 5.2, Main 판단).
pub const COMMAND_QUEUE_CAPACITY: usize = 4096;
/// 그중 끝에서 사건 명령만 쓰는 칸 수.
pub const EVENT_RESERVE: usize = 1024;

/// 명령 등급(설계 5.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandClass {
    /// 음량·EQ·튜닝 같은 설정. 엔진이 멈춘 동안에도 넣는다(재동기화가 덮지 않는 값이 있다).
    State,
    /// 계속 들어오는 위치. 엔진이 돌 때만 넣는다.
    Position,
    /// 재생·정지·그룹·방 비우기. 예약 칸까지 쓴다.
    Event,
}

/// 넣기 결과. 버린 것도 호출한 쪽에는 오류가 아니다(설계 처리 방식 A).
#[derive(Debug, PartialEq, Eq)]
pub enum Sent {
    Queued,
    Dropped,
}

/// 사건 명령을 넣지 못했다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandRejected {
    QueueFull,
}

impl std::fmt::Display for CommandRejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CommandRejected::QueueFull => write!(f, "명령 큐가 가득 찼다"),
        }
    }
}

/// 지금까지 버리거나 거절한 수.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DropCounts {
    pub state_dropped: u64,
    pub position_dropped: u64,
    pub events_rejected: u64,
}

pub struct CommandQueue {
    tx: Sender<AudioCommand>,
    rx: Receiver<AudioCommand>,
    capacity: usize,
    reserve: usize,
    state_dropped: AtomicU64,
    position_dropped: AtomicU64,
    events_rejected: AtomicU64,
}

impl CommandQueue {
    /// `capacity`칸을 처음에 한 번 잡는다(칸 크기 = 가장 큰 명령). 끝 `reserve`칸은 사건 전용.
    pub fn new(capacity: usize, reserve: usize) -> Self {
        let (tx, rx) = crossbeam_channel::bounded(capacity);
        Self {
            tx,
            rx,
            capacity,
            reserve,
            state_dropped: AtomicU64::new(0),
            position_dropped: AtomicU64::new(0),
            events_rejected: AtomicU64::new(0),
        }
    }

    /// 기다리지 않고 넣어 본다(설계 5.2 표). `engine_active`는 오디오 엔진이 큐를 비우는 중인가(`ENGINE_ACTIVE`).
    /// 넣지 못한 명령은 이 함수 안(보내는 쪽 스레드)에서 버려진다.
    pub fn send(&self, cmd: AudioCommand, class: CommandClass, engine_active: bool) -> Result<Sent, CommandRejected> {
        if class == CommandClass::Position && !engine_active {
            self.position_dropped.fetch_add(1, Ordering::Relaxed);
            return Ok(Sent::Dropped);
        }
        // 길이를 본 뒤 넣기까지 다른 스레드가 넣을 수 있어 경계는 보내는 스레드 수만큼 어긋날 수 있다(허용).
        if class != CommandClass::Event && self.tx.len() >= self.capacity.saturating_sub(self.reserve) {
            self.count_dropped(class);
            return Ok(Sent::Dropped);
        }
        match self.tx.try_send(cmd) {
            Ok(()) => Ok(Sent::Queued),
            Err(crossbeam_channel::TrySendError::Full(_)) if class == CommandClass::Event => {
                self.events_rejected.fetch_add(1, Ordering::Relaxed);
                Err(CommandRejected::QueueFull)
            }
            // 받는 쪽을 이 구조가 쥐고 있어 끊기지 않지만, 끊겨도 넣지 못한 것으로 센다.
            Err(_) => {
                self.count_dropped(class);
                Ok(Sent::Dropped)
            }
        }
    }

    fn count_dropped(&self, class: CommandClass) {
        match class {
            CommandClass::Position => self.position_dropped.fetch_add(1, Ordering::Relaxed),
            CommandClass::State => self.state_dropped.fetch_add(1, Ordering::Relaxed),
            CommandClass::Event => self.events_rejected.fetch_add(1, Ordering::Relaxed),
        };
    }

    /// 받는 쪽 복제. 오디오 콜백과 재시작 비우기가 `try_recv`로만 쓴다.
    pub fn receiver(&self) -> Receiver<AudioCommand> {
        self.rx.clone()
    }

    pub fn len(&self) -> usize {
        self.tx.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tx.is_empty()
    }

    pub fn counts(&self) -> DropCounts {
        DropCounts {
            state_dropped: self.state_dropped.load(Ordering::Relaxed),
            position_dropped: self.position_dropped.load(Ordering::Relaxed),
            events_rejected: self.events_rejected.load(Ordering::Relaxed),
        }
    }
}

/// 묶음 로그 간격(설계 5.3).
pub const DROP_LOG_INTERVAL_MS: u64 = 10_000;

/// 묶음 로그에 세는 종류. 위치 명령을 버린 것은 정상 동작이라 세지 않는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropKind {
    StateDropped,
    EventRejected,
}

/// 큐가 가득 차 버리거나 거절한 것을 로그에 묶어 적는다(설계 5.3). 처음 한 번은 바로 한 줄, 그 뒤로는 세기만 하다가
/// 마지막 줄에서 10초가 지난 뒤의 다음 기록 때 묶은 줄을 돌려준다. 보내는 쪽 스레드에서 부른다(콜백 아님).
pub struct DropLog {
    logged_once: AtomicBool,
    last_line_ms: AtomicU64,
    pending_state: AtomicU64,
    pending_events: AtomicU64,
}

impl Default for DropLog {
    fn default() -> Self {
        Self::new()
    }
}

impl DropLog {
    pub fn new() -> Self {
        Self {
            logged_once: AtomicBool::new(false),
            last_line_ms: AtomicU64::new(0),
            pending_state: AtomicU64::new(0),
            pending_events: AtomicU64::new(0),
        }
    }

    /// 하나를 센다. 지금 로그에 적을 줄이 있으면 돌려준다.
    pub fn note(&self, kind: DropKind, now_ms: u64) -> Option<String> {
        match kind {
            DropKind::StateDropped => self.pending_state.fetch_add(1, Ordering::Relaxed),
            DropKind::EventRejected => self.pending_events.fetch_add(1, Ordering::Relaxed),
        };
        if !self.logged_once.swap(true, Ordering::AcqRel) {
            self.last_line_ms.store(now_ms, Ordering::Release);
            self.pending_state.store(0, Ordering::Relaxed);
            self.pending_events.store(0, Ordering::Relaxed);
            return Some(match kind {
                DropKind::StateDropped => {
                    "명령 큐가 가득 차 상태 명령을 버렸다(오디오 엔진이 큐를 비우지 못하는 중, 이후 10초마다 묶어 적는다)"
                }
                DropKind::EventRejected => {
                    "명령 큐가 가득 차 재생·정지 명령을 거절했다(오디오 엔진이 큐를 비우지 못하는 중, 이후 10초마다 묶어 적는다)"
                }
            }
            .to_string());
        }
        let last = self.last_line_ms.load(Ordering::Acquire);
        if now_ms.saturating_sub(last) < DROP_LOG_INTERVAL_MS {
            return None;
        }
        // 여러 보내는 스레드가 동시에 와도 한 줄만 적는다.
        if self
            .last_line_ms
            .compare_exchange(last, now_ms, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return None;
        }
        let state = self.pending_state.swap(0, Ordering::Relaxed);
        let events = self.pending_events.swap(0, Ordering::Relaxed);
        Some(format!(
            "명령 큐가 가득 차 상태 명령 {state}개를 버리고 재생·정지 {events}개를 거절했다(최근 10초)"
        ))
    }
}

impl From<CommandRejected> for crate::api::error::AtmosError {
    fn from(_: CommandRejected) -> Self {
        Self {
            message: "명령 큐가 가득 차 재생·정지 명령을 거절했다".to_string(),
        }
    }
}
