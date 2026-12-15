use futures_lite::future::FutureExt;
use log::*;
use matrix_drawing::transmitted_data::{Brightness, TransmittedData};
use std::{
    collections::HashMap,
    fmt::Debug,
    future::Future,
    net::SocketAddr,
    pin::Pin,
    task::{Context, Poll},
};
use thiserror::Error;
use tokio::{
    io::{self, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    select,
    sync::mpsc::{self, error::TrySendError},
    task::{self, JoinHandle},
    time::{Duration, Instant, sleep, sleep_until, timeout},
};
use tokio_serial::{SerialPortBuilder, SerialPortBuilderExt, SerialStream};
use uwh_common::game_snapshot::{EncodingError, GamePeriod, GameSnapshot, GameSnapshotNoHeap};

/// Time budget for retrying a *transient* serial-open failure, plus the initial
/// backoff step (doubled each attempt, capped by the budget). This bounds when a
/// new attempt may *start*; the final backoff sleep runs to completion, so
/// worst-case wall time is up to one extra backoff beyond the budget. Sized for
/// the brief window during a restart where the exiting process is still
/// releasing the port.
/// 🔧 PI: confirm/tune on the spare Pi during the 5×-restart test.
const SERIAL_OPEN_RETRY_BUDGET: Duration = Duration::from_millis(2000);
const SERIAL_OPEN_RETRY_INITIAL: Duration = Duration::from_millis(100);

/// Whether a serial-open error is worth retrying. `true` for a device that
/// exists but is momentarily unavailable (e.g. still held by the exiting
/// process during a restart); `false` for an absent/misconfigured device, which
/// would only delay startup if retried.
///
/// A port held under the kernel's exclusive lock (`TIOCEXCL`) — the
/// restart-overlap case we care about most — fails with `EBUSY`, which
/// serialport 4.7.3 maps to `ErrorKind::Unknown` (it drops the raw errno), so
/// `Unknown` MUST count as transient. An absent path fails with
/// `Io(NotFound)`, which stays excluded so a missing panel skips immediately
/// with no startup penalty.
/// 🔧 PI: confirm on the spare Pi that a held port surfaces as `Unknown` (log
/// the actual `ErrorKind`); adjust this allowlist if it differs.
fn is_transient_serial_error(e: &tokio_serial::Error) -> bool {
    use tokio_serial::ErrorKind;
    matches!(
        e.kind(),
        ErrorKind::Unknown
            | ErrorKind::Io(std::io::ErrorKind::PermissionDenied)
            | ErrorKind::Io(std::io::ErrorKind::WouldBlock)
            | ErrorKind::Io(std::io::ErrorKind::TimedOut)
    )
}

/// Open one serial port, retrying transient failures within a bounded budget,
/// and skipping (logging) a permanent failure instead of panicking. A missing
/// or unopenable port simply means the LED panel is unavailable — it must never
/// crash startup or a restart.
fn open_one_serial_port_with_retry(builder: SerialPortBuilder) -> Option<SerialStream> {
    let deadline = std::time::Instant::now() + SERIAL_OPEN_RETRY_BUDGET;
    let mut backoff = SERIAL_OPEN_RETRY_INITIAL;
    loop {
        match builder.clone().open_native_async() {
            Ok(port) => return Some(port),
            Err(e) => {
                if is_transient_serial_error(&e) && std::time::Instant::now() < deadline {
                    warn!("Serial port busy, retrying in {backoff:?}: {e}");
                    std::thread::sleep(backoff);
                    backoff = (backoff * 2).min(SERIAL_OPEN_RETRY_BUDGET);
                    continue;
                }
                error!("Failed to open serial port; the LED panel will be retried every 2 s: {e}");
                return None;
            }
        }
    }
}

/// Open each serial port (see `open_one_serial_port_with_retry`), pairing it
/// with its builder. A port that fails to open is kept as `(builder, None)` so
/// its worker keeps retrying it in the background.
fn open_serial_ports(
    builders: Vec<SerialPortBuilder>,
) -> Vec<(SerialPortBuilder, Option<SerialStream>)> {
    builders
        .into_iter()
        .map(|builder| {
            let stream = open_one_serial_port_with_retry(builder.clone());
            (builder, stream)
        })
        .collect()
}

const TIMEOUT: Duration = Duration::from_millis(500);
const SERIAL_SEND_SPACING: Duration = Duration::from_millis(100);
/// How often a lost (or never-opened) LED panel serial port is reopened.
const SERIAL_RECONNECT_INTERVAL: Duration = Duration::from_secs(2);
const WORKER_CHANNEL_LEN: usize = 4;
const FLASH_DURATION: Duration = Duration::from_millis(300); // Used by the simulator
const FLASH_LENGTH: u8 = 3; // Number of transmit cycles to flash for (each cycle is 100ms)

#[derive(Debug)]
pub struct UpdateSender {
    tx: mpsc::Sender<ServerMessage>,
    server_join: JoinHandle<()>,
    listener_join: JoinHandle<()>,
}

impl UpdateSender {
    pub fn new(
        initial: Vec<SerialPortBuilder>,
        binary_port: u16,
        json_port: u16,
        hide_time: bool,
        beep_test: bool,
        initial_layout: crate::sim_frame::FrontDisplayLayout,
    ) -> Self {
        let (tx, rx) = mpsc::channel(8);

        // Pair each port with its builder, so the worker can open it later if it
        // failed at startup, or reopen it if the connection is lost.
        let initial = open_serial_ports(initial);

        let server_join =
            task::spawn(Server::new(rx, initial, hide_time, beep_test, initial_layout).run_loop());

        let listener_join = task::spawn(listener_loop(tx.clone(), binary_port, json_port));

        Self {
            tx,
            server_join,
            listener_join,
        }
    }

    pub fn send_snapshot(
        &self,
        snapshot: GameSnapshot,
        white_on_right: bool,
        brightness: Brightness,
    ) -> Result<(), TrySendError<Box<GameSnapshot>>> {
        self.tx
            .try_send(ServerMessage::NewSnapshot(
                Box::new(snapshot),
                white_on_right,
                brightness,
            ))
            .map_err(|e| match e {
                TrySendError::Full(ServerMessage::NewSnapshot(snapshot, _, _)) => {
                    TrySendError::Full(snapshot)
                }
                TrySendError::Closed(ServerMessage::NewSnapshot(snapshot, _, _)) => {
                    TrySendError::Closed(snapshot)
                }
                _ => unreachable!(),
            })
    }

    pub fn get_trigger_flash_fn(
        &self,
    ) -> impl Send + Fn() -> Result<(), TrySendError<ServerMessage>> + use<> {
        let tx = self.tx.clone();
        move || tx.try_send(ServerMessage::TriggerFlash)
    }

    pub fn set_hide_time(&self, hide_time: bool) -> Result<(), TrySendError<bool>> {
        self.tx
            .try_send(ServerMessage::SetHideTime(hide_time))
            .map_err(|e| match e {
                TrySendError::Full(ServerMessage::SetHideTime(hide_time)) => {
                    TrySendError::Full(hide_time)
                }
                TrySendError::Closed(ServerMessage::SetHideTime(hide_time)) => {
                    TrySendError::Closed(hide_time)
                }
                _ => unreachable!(),
            })
    }

    pub fn set_layout(
        &self,
        layout: crate::sim_frame::FrontDisplayLayout,
    ) -> Result<(), TrySendError<crate::sim_frame::FrontDisplayLayout>> {
        self.tx
            .try_send(ServerMessage::SetLayout(layout))
            .map_err(|e| match e {
                TrySendError::Full(ServerMessage::SetLayout(layout)) => TrySendError::Full(layout),
                TrySendError::Closed(ServerMessage::SetLayout(layout)) => {
                    TrySendError::Closed(layout)
                }
                _ => unreachable!(),
            })
    }
}

impl Drop for UpdateSender {
    fn drop(&mut self) {
        if self.tx.try_send(ServerMessage::Stop).is_err() {
            self.server_join.abort();
        }
        self.listener_join.abort();
    }
}

#[derive(Debug, Error)]
enum WorkerError {
    #[error("The sender closed the channel")]
    ChannelClosed,
    #[error("The sender sent an illegal first message")]
    IllegalMessage,
    #[error(transparent)]
    EncodingError(#[from] EncodingError),
    #[error(transparent)]
    IoError(#[from] io::Error),
}

async fn worker_loop<T: AsyncWrite + Debug + Unpin + Send>(
    mut rx: mpsc::Receiver<Vec<u8>>,
    mut write: T,
) -> Result<(), WorkerError> {
    loop {
        let data = rx.recv().await.ok_or(WorkerError::ChannelClosed)?;

        match timeout(TIMEOUT, write.write_all(&data[..])).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                error!("Send to {:?} failed: {e:?}", write);
                Err(e)?;
            }
            Err(_) => {
                warn!("Send to {:?} timed out", write);
            }
        }
    }
}

#[derive(Debug)]
enum SerialWorkerMessage {
    NewSnapshot(GameSnapshotNoHeap, bool, Brightness),
    TriggerFlash,
}

/// The write side of the LED panel's serial port. It exists so tests can
/// stand in a fake port for the real one.
trait PanelPort: Send + 'static {
    fn try_write(&mut self, buf: &[u8]) -> std::io::Result<usize>;
}

impl PanelPort for SerialStream {
    fn try_write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        SerialStream::try_write(self, buf)
    }
}

/// Feeds the LED panel every `SERIAL_SEND_SPACING`. If the port is lost (or
/// was never opened: `initial` is `None`), it is reopened with `open` every
/// `SERIAL_RECONNECT_INTERVAL` until it comes back, without ever blocking.
async fn serial_worker_loop<P, F>(
    mut rx: mpsc::Receiver<SerialWorkerMessage>,
    initial: Option<P>,
    mut open: F,
    beep_test: bool,
) -> Result<(), WorkerError>
where
    P: PanelPort,
    F: FnMut() -> Result<P, tokio_serial::Error> + Send + 'static,
{
    let mut port = initial;
    // With no initial port the startup routine has just tried and failed, so
    // the first reopen waits one interval.
    let mut next_reopen = if port.is_none() {
        Some(Instant::now() + SERIAL_RECONNECT_INTERVAL)
    } else {
        None
    };
    // Whether a failed reopen has already been logged during this outage.
    let mut reopen_failure_logged = false;

    let msg = rx.recv().await.ok_or(WorkerError::ChannelClosed)?;
    let (snapshot, white_on_right, brightness) = match msg {
        SerialWorkerMessage::NewSnapshot(snapshot, white_on_right, brightness) => {
            (snapshot, white_on_right, brightness)
        }
        SerialWorkerMessage::TriggerFlash => {
            return Err(WorkerError::IllegalMessage);
        }
    };

    let mut data = TransmittedData {
        snapshot,
        flash: false,
        beep_test,
        brightness,
        white_on_right,
    };
    let mut bytes = data.encode()?;

    let mut next_send = Instant::now() + SERIAL_SEND_SPACING;
    let mut counter = 0u8;

    loop {
        select! {
            _ = sleep_until(next_send) => {
                if let Some(write) = port.as_mut() {
                    match write.try_write(&bytes[..]) {
                        Ok(bytes_written) if bytes_written == bytes.len() => {},
                        Ok(bytes_written) => warn!("An incorrect number of bytes was written to the serial port: {bytes_written}"),
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                            warn!("Error writing to serial port: {e:?}");
                        }
                        Err(e) => {
                            error!("LED panel connection lost; retrying every 2 s: {e:?}");
                            port = None;
                            next_reopen = Some(Instant::now() + SERIAL_RECONNECT_INTERVAL);
                            reopen_failure_logged = false;
                        }
                    }
                }
                next_send += SERIAL_SEND_SPACING;
                if data.flash {
                    counter += 1;
                    if counter >= FLASH_LENGTH {
                        data.flash = false;
                        bytes = data.encode()?;
                    }
                } else {
                    counter = 0;
                }
            }
            // The deadline is only polled when a reopen is scheduled.
            _ = sleep_until(next_reopen.unwrap_or(next_send)), if next_reopen.is_some() => {
                match open() {
                    Ok(reopened) => {
                        info!("LED panel reconnected");
                        port = Some(reopened);
                        next_reopen = None;
                    }
                    Err(e) => {
                        if !reopen_failure_logged {
                            warn!("Could not reopen the LED panel serial port; still retrying every 2 s: {e}");
                            reopen_failure_logged = true;
                        }
                        next_reopen = Some(Instant::now() + SERIAL_RECONNECT_INTERVAL);
                    }
                }
            }
            recv = rx.recv() => {
                match recv {
                    Some(SerialWorkerMessage::NewSnapshot(snapshot, white_on_right, brightness)) => {
                        data.snapshot = snapshot;
                        data.white_on_right = white_on_right;
                        data.brightness = brightness;
                        bytes = data.encode()?;
                    }
                    Some(SerialWorkerMessage::TriggerFlash) => {
                        data.flash = true;
                        bytes = data.encode()?;
                    }
                    None => return Err(WorkerError::ChannelClosed),
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SendType {
    Binary,
    Json,
}

#[derive(Debug)]
enum WorkerTx {
    Binary(mpsc::Sender<Vec<u8>>),
    Json(mpsc::Sender<Vec<u8>>),
    Serial(mpsc::Sender<SerialWorkerMessage>),
}

#[derive(Debug)]
struct WorkerHandle {
    tx: WorkerTx,
    join: JoinHandle<Result<(), WorkerError>>,
}

impl WorkerHandle {
    fn new_binary(tx: mpsc::Sender<Vec<u8>>, join: JoinHandle<Result<(), WorkerError>>) -> Self {
        WorkerHandle {
            tx: WorkerTx::Binary(tx),
            join,
        }
    }

    fn new_json(tx: mpsc::Sender<Vec<u8>>, join: JoinHandle<Result<(), WorkerError>>) -> Self {
        WorkerHandle {
            tx: WorkerTx::Json(tx),
            join,
        }
    }

    fn new_serial(
        tx: mpsc::Sender<SerialWorkerMessage>,
        join: JoinHandle<Result<(), WorkerError>>,
    ) -> Self {
        WorkerHandle {
            tx: WorkerTx::Serial(tx),
            join,
        }
    }

    fn is_binary(&self) -> bool {
        matches!(self.tx, WorkerTx::Binary(_))
    }

    fn is_json(&self) -> bool {
        matches!(self.tx, WorkerTx::Json(_))
    }

    fn is_serial(&self) -> bool {
        matches!(self.tx, WorkerTx::Serial(_))
    }

    fn send(
        &self,
        binary: &[u8],
        json: &[u8],
        snapshot: &GameSnapshotNoHeap,
        white_on_right: bool,
        brightness: Brightness,
    ) -> Result<(), TrySendError<String>> {
        match self.tx {
            WorkerTx::Binary(ref tx) => tx.try_send(Vec::from(binary)).map_err(error_formatter),
            WorkerTx::Json(ref tx) => tx.try_send(Vec::from(json)).map_err(error_formatter),
            WorkerTx::Serial(ref tx) => tx
                .try_send(SerialWorkerMessage::NewSnapshot(
                    snapshot.clone(),
                    white_on_right,
                    brightness,
                ))
                .map_err(error_formatter),
        }
    }
}

fn error_formatter<T: Debug>(old: TrySendError<T>) -> TrySendError<String> {
    // Preserve the Full vs Closed distinction. A Full channel is a
    // transient back-pressure signal — the worker is briefly busy and
    // the next snapshot will get through. A Closed channel is terminal
    // — the worker has exited and the client connection is gone.
    // Conflating the two would close live connections under temporary
    // load (the v0.4.1 Windows + BeepTest panel-sim regression).
    match old {
        TrySendError::Closed(o) => TrySendError::Closed(format!("{o:?}")),
        TrySendError::Full(o) => TrySendError::Full(format!("{o:?}")),
    }
}

#[derive(Debug)]
pub enum ServerMessage {
    NewConnection(SendType, TcpStream),
    NewSnapshot(Box<GameSnapshot>, bool, Brightness),
    TriggerFlash,
    Stop,
    SetHideTime(bool),
    SetLayout(crate::sim_frame::FrontDisplayLayout),
}

#[derive(Debug)]
struct Server {
    next_id: usize,
    senders: HashMap<usize, WorkerHandle>,
    rx: mpsc::Receiver<ServerMessage>,
    has_binary: bool,
    has_json: bool,
    snapshot: GameSnapshotNoHeap,
    white_on_right: bool,
    brightness: Brightness,
    flash: bool,
    binary: Vec<u8>,
    json: Vec<u8>,
    hide_time: bool,
    beep_test: bool,
    layout: crate::sim_frame::FrontDisplayLayout,
}

impl Server {
    pub fn new(
        rx: mpsc::Receiver<ServerMessage>,
        initial: Vec<(SerialPortBuilder, Option<SerialStream>)>,
        hide_time: bool,
        beep_test: bool,
        initial_layout: crate::sim_frame::FrontDisplayLayout,
    ) -> Self {
        let mut server = Server {
            next_id: 0,
            senders: HashMap::new(),
            rx,
            has_binary: false,
            has_json: false,
            snapshot: Default::default(),
            white_on_right: false,
            brightness: Brightness::Low,
            flash: false,
            binary: Vec::new(),
            json: Vec::new(),
            hide_time,
            beep_test,
            layout: initial_layout,
        };

        for (builder, stream) in initial {
            server.add_serial_sender(builder, stream);
        }

        server
    }

    fn add_sender<T: 'static + AsyncWrite + Debug + Unpin + Send>(
        &mut self,
        send_type: SendType,
        sender: T,
    ) -> usize {
        let (tx, rx) = mpsc::channel(WORKER_CHANNEL_LEN);
        let join = task::spawn(worker_loop(rx, sender));

        let new_id = self.next_id;
        self.senders.insert(
            new_id,
            match send_type {
                SendType::Binary => WorkerHandle::new_binary(tx, join),
                SendType::Json => WorkerHandle::new_json(tx, join),
            },
        );
        self.next_id += 1;

        match send_type {
            SendType::Binary => self.has_binary = true,
            SendType::Json => self.has_json = true,
        };

        new_id
    }

    fn add_serial_sender(&mut self, builder: SerialPortBuilder, initial: Option<SerialStream>) {
        let (tx, rx) = mpsc::channel(WORKER_CHANNEL_LEN);
        // One non-blocking open attempt per call: this runs on the shared
        // runtime, so never use `open_one_serial_port_with_retry` (it sleeps)
        // or anything else that waits here.
        let open = move || builder.clone().open_native_async();
        let join = task::spawn(serial_worker_loop(rx, initial, open, self.beep_test));

        self.senders
            .insert(self.next_id, WorkerHandle::new_serial(tx, join));
        self.next_id += 1;

        self.has_binary = true;
    }

    fn check_types(&mut self) {
        self.has_binary = self.senders.iter().any(|(_, handle)| handle.is_binary());
        self.has_json = self.senders.iter().any(|(_, handle)| handle.is_json());
    }

    fn encode(&mut self, new_snapshot: GameSnapshot) {
        self.json = if self.has_json {
            (serde_json::to_string(&new_snapshot).unwrap() + "\n").into_bytes()
        } else {
            Vec::new()
        };

        let next_time = new_snapshot.next_period_len_secs.unwrap_or(0) as u16;

        self.snapshot = new_snapshot.into();

        if self.hide_time {
            match self.snapshot.current_period {
                GamePeriod::BetweenGames
                | GamePeriod::HalfTime
                | GamePeriod::OvertimeHalfTime
                | GamePeriod::PreOvertime
                | GamePeriod::PreSuddenDeath => {
                    // `next_time` is the sudden death maximum when there is one, and 0
                    // when there is not (an unlimited sudden death has no length).
                    if self.snapshot.secs_in_period < 10 {
                        self.snapshot.secs_in_period = next_time;
                    };
                }
                GamePeriod::FirstHalf
                | GamePeriod::OvertimeFirstHalf
                | GamePeriod::OvertimeSecondHalf
                | GamePeriod::SecondHalf
                | GamePeriod::SuddenDeath => {}
            }
        }

        self.encode_flash();
    }

    fn encode_flash(&mut self) {
        self.binary = if self.has_binary {
            Vec::from(
                crate::sim_frame::SimFrame {
                    layout: self.layout,
                    data: TransmittedData {
                        white_on_right: self.white_on_right,
                        flash: self.flash,
                        beep_test: self.beep_test,
                        brightness: self.brightness,
                        snapshot: self.snapshot.clone(),
                    },
                }
                .encode()
                .unwrap(),
            )
        } else {
            Vec::new()
        };
    }

    fn send_to_workers(&mut self, only_binary: bool) {
        let filter = |(_, handle): &(_, &WorkerHandle)| {
            if only_binary {
                handle.is_binary()
            } else {
                true
            }
        };

        let mut to_drop = vec![];
        for (id, handle) in self.senders.iter().filter(filter) {
            if let Err(e) = handle.send(
                &self.binary,
                &self.json,
                &self.snapshot,
                self.white_on_right,
                self.brightness,
            ) {
                match e {
                    TrySendError::Closed(_) => {
                        info!("Worker channel closed");
                        to_drop.push(*id);
                    }
                    TrySendError::Full(_) => {
                        // Back-pressure: the worker hasn't drained yet
                        // (e.g. the sim is still initialising). Drop
                        // this snapshot; the next tick re-sends fresh
                        // state. Keep the handle — the connection is
                        // still alive.
                        warn!("Worker channel full, dropping snapshot");
                    }
                }
            }
        }
        for id in to_drop {
            self.senders.remove(&id);
        }
    }

    pub async fn run_loop(mut self) {
        let mut flash_ends = None;

        loop {
            let flash_end = if let Some(time) = flash_ends {
                FlashEnd::Time(Box::pin(sleep_until(time)))
            } else {
                FlashEnd::Never(core::future::pending())
            };

            select! {
                _ = flash_end => {
                    self.flash = false;
                    // A timer left in the past is always ready, so the loop would spin
                    flash_ends = None;
                }
                msg = self.rx.recv() => {
                    match msg {
                        Some(ServerMessage::NewConnection(send_type, stream)) => {
                            let new_id = self.add_sender(send_type, stream);
                            self.check_types();
                            // Replay the most recent buffered state to the new
                            // client so it has data to render immediately, instead
                            // of waiting for the next snapshot tick from the
                            // tournament manager. Fixes the "Panel Simulator
                            // stays black after Restart-to-Apply" bug, where the
                            // newly-spawned simulator connects but had no data
                            // until a tick arrived.
                            if !self.binary.is_empty() || !self.json.is_empty() {
                                if let Some(handle) = self.senders.get(&new_id) {
                                    if let Err(e) = handle.send(
                                        &self.binary,
                                        &self.json,
                                        &self.snapshot,
                                        self.white_on_right,
                                        self.brightness,
                                    ) {
                                        error!(
                                            "Error replaying latest snapshot to new client {new_id}: {e:?}"
                                        );
                                    }
                                }
                            }
                        }
                        Some(ServerMessage::NewSnapshot(snapshot, white_on_right, brightness)) => {
                            self.white_on_right = white_on_right;
                            self.brightness = brightness;
                            self.encode(*snapshot);
                            self.send_to_workers(false);
                        }
                        Some(ServerMessage::TriggerFlash) => {
                            self.flash = true;
                            flash_ends = Some(Instant::now() + FLASH_DURATION);
                            self.encode_flash();
                            self.send_to_workers(true);  // Send to the binary listeners
                            for (_, handle) in self.senders.iter().filter(|(_, handle)| handle.is_serial()) {
                                if let WorkerTx::Serial(tx) = &handle.tx {
                                    if let Err(e) = tx.try_send(SerialWorkerMessage::TriggerFlash) {
                                        error!("Error sending to serial worker: {e:?}");
                                    }
                                }
                            }
                        }
                        Some(ServerMessage::Stop) => {
                            break;
                        }
                        Some(ServerMessage::SetHideTime(hide_time)) => {
                            self.hide_time = hide_time
                        }
                        Some(ServerMessage::SetLayout(layout)) => {
                            self.layout = layout;
                            self.encode_flash();
                            self.send_to_workers(true);
                        }
                        None => {
                            break;
                        }
                    }
                }
            }
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        for handle in self.senders.values() {
            handle.join.abort();
        }
    }
}

/// Time budget + initial backoff for retrying a transient (port-in-use) bind.
/// The budget bounds when a new attempt may *start*; the final backoff sleep
/// runs to completion, so worst-case wall time is up to one extra backoff beyond
/// the budget — about 3.1s at these values.
///
/// That is per *bind*. A port pays it twice only when its IPv6 bind fails and the
/// IPv4 bind is therefore retried as well, so a fully contested port can take
/// twice that before it is reported. The two ports bind concurrently, so a second
/// port adds nothing.
/// 🔧 PI: confirm/tune on the spare Pi during the 5×-restart test.
const TCP_BIND_RETRY_BUDGET: Duration = Duration::from_millis(2000);
const TCP_BIND_RETRY_INITIAL: Duration = Duration::from_millis(100);

/// The address family a bind address belongs to, for log lines that would
/// otherwise be indistinguishable between the two binds made for one port.
fn family_of(addr: &str) -> &'static str {
    if addr.contains(':') { "IPv6" } else { "IPv4" }
}

/// A bind failure is worth retrying only when the address is momentarily still
/// in use (e.g. held by the exiting process during a restart).
fn is_transient_bind_error(e: &io::Error) -> bool {
    matches!(e.kind(), std::io::ErrorKind::AddrInUse)
}

/// Bind a TCP listener, retrying an `AddrInUse` failure within `budget` (with
/// exponential backoff from `initial`) before giving up and returning the error.
/// Any non-transient error gives up immediately. Never panics.
///
/// Failure is logged at debug level only. On some platforms one address family
/// failing is routine, so whether it deserves an error is not knowable here;
/// [`bind_report`] sees both attempts and owns the error-level log.
async fn bind_with_retry(
    addr: (&str, u16),
    label: &str,
    budget: Duration,
    initial: Duration,
) -> Result<TcpListener, io::Error> {
    let deadline = Instant::now() + budget;
    let mut backoff = initial;
    let mut retried = false;
    loop {
        match TcpListener::bind(addr).await {
            Ok(listener) => {
                // Contention that resolved itself is the signal the restart
                // testing on the Pi looks for, so report it once at the default
                // level — without the per-attempt noise below.
                if retried {
                    info!(
                        "{label} port {} on {} was in use, and was claimed after retrying",
                        addr.1,
                        family_of(addr.0)
                    );
                }
                return Ok(listener);
            }
            Err(e) => {
                if is_transient_bind_error(&e) && Instant::now() < deadline {
                    // Say once, at the default level, that the start is waiting
                    // on a busy port; the rest of the attempts stay at debug.
                    if !retried {
                        info!(
                            "{label} port {} is in use on {}; retrying",
                            addr.1,
                            family_of(addr.0)
                        );
                    }
                    retried = true;
                    debug!("{label} port {} in use, retrying in {backoff:?}", addr.1);
                    sleep(backoff).await;
                    backoff = (backoff * 2).min(budget);
                    continue;
                }
                debug!(
                    "Failed to bind {label} port {} on {}: {e}",
                    addr.1,
                    family_of(addr.0)
                );
                return Err(e);
            }
        }
    }
}

/// One port's two bind attempts: `Ok(())` where a listener was created, or the
/// reason, in the operating system's own words, why there is none.
#[derive(Debug)]
struct PortBinds {
    label: &'static str,
    port: u16,
    v6: Result<(), String>,
    v4: Result<(), String>,
}

impl PortBinds {
    /// Whether this port ended up with any listener at all.
    fn is_live(&self) -> bool {
        self.v6.is_ok() || self.v4.is_ok()
    }

    /// What the operating system said about whichever attempts failed, quoted
    /// rather than interpreted: a guessed cause sends the operator hunting for
    /// the wrong thing.
    fn reasons(&self) -> String {
        match (&self.v6, &self.v4) {
            (Err(v6), Err(v4)) => format!("IPv6: {v6}; IPv4: {v4}"),
            (Err(v6), Ok(())) => format!("IPv6: {v6}"),
            (Ok(()), Err(v4)) => format!("IPv4: {v4}"),
            (Ok(()), Ok(())) => String::new(),
        }
    }
}

/// What a completed round of binds should be written to the log as.
#[derive(Debug, Default)]
struct BindReport {
    /// Logged at error level: a port with no listener at all, which means that
    /// feed is not served.
    errors: Vec<String>,
    /// Logged at info level: one address family's listener was not created while
    /// the other was.
    ///
    /// Stated as a fact with no verdict attached. Whether it matters depends on
    /// whether this system's IPv6 listener already serves IPv4 clients — a
    /// runtime kernel setting that refbox deliberately does not try to work out.
    /// The note must not say this is normal, either: on a system where the two
    /// families are separate, this line appears *only* when something really is
    /// holding the other address, and calling that normal would hide the exact
    /// failure this reporting exists to surface.
    notes: Vec<String>,
    /// The listeners that were created. `None` when none were, so that refbox
    /// never claims listeners started when none have.
    started: Option<String>,
}

/// Group ports by the reason their listener was missing, so that the ordinary
/// case — every port failing the same way — is one line rather than one each.
fn group_by_reason(entries: Vec<(String, String)>) -> Vec<(String, Vec<String>)> {
    let mut grouped: Vec<(String, Vec<String>)> = Vec::new();
    for (reason, port) in entries {
        match grouped.iter_mut().find(|(r, _)| *r == reason) {
            Some((_, ports)) => ports.push(port),
            None => grouped.push((reason, vec![port])),
        }
    }
    grouped
}

/// Turn the outcome of the bind attempts into exactly what belongs in the log.
/// This function owns every message about binding, so that one failure produces
/// one line rather than several.
fn bind_report(ports: &[PortBinds]) -> BindReport {
    let mut report = BindReport::default();
    let mut live = Vec::new();
    let mut no_v4 = Vec::new();
    let mut no_v6 = Vec::new();

    for (i, p) in ports.iter().enumerate() {
        let (label, port) = (p.label, p.port);
        match (p.v6.is_ok(), p.v4.is_ok()) {
            (true, true) => live.push(format!("{label} port {port} (IPv6, IPv4)")),
            (true, false) => {
                if let Err(reason) = &p.v4 {
                    no_v4.push((reason.clone(), format!("{label} port {port}")));
                }
                live.push(format!("{label} port {port} (IPv6)"));
            }
            (false, true) => {
                if let Err(reason) = &p.v6 {
                    no_v6.push((reason.clone(), format!("{label} port {port}")));
                }
                live.push(format!("{label} port {port} (IPv4)"));
            }
            (false, false) => {
                // A port number configured for two feeds cannot serve both. Say
                // that, rather than quoting an "address in use" the operator
                // would go hunting for. The other feed is only to blame if it
                // actually got a listener — when a third party holds the port,
                // both feeds lose it and neither took it from the other. Port 0
                // means "any free port", so two of those do not clash.
                let claimed_first = (port != 0)
                    .then(|| {
                        ports
                            .iter()
                            .enumerate()
                            .find(|(j, q)| *j != i && q.port == port && q.is_live())
                            .map(|(_, q)| q.label)
                    })
                    .flatten();

                report.errors.push(match claimed_first {
                    Some(other) => format!(
                        "No listener on {label} port {port}: the {other} feed is configured \
                         on the same port and claimed it first, so the {label} feed cannot \
                         be served. Give the two feeds different port numbers. The system \
                         reported {}.",
                        p.reasons()
                    ),
                    None => format!(
                        "No listener on {label} port {port}: refbox will not serve the \
                         {label} feed at all. The system reported {}.",
                        p.reasons()
                    ),
                });
            }
        }
    }

    for (reason, labels) in group_by_reason(no_v4) {
        report.notes.push(format!(
            "No separate IPv4 listener for {} ({reason}). If an IPv4 client cannot \
             connect to one of those ports, this is why.",
            labels.join(", ")
        ));
    }
    for (reason, labels) in group_by_reason(no_v6) {
        report.notes.push(format!(
            "No IPv6 listener for {} ({reason}). If an IPv6 client cannot connect to \
             one of those ports, this is why.",
            labels.join(", ")
        ));
    }

    report.started = (!live.is_empty()).then(|| format!("Listeners started: {}", live.join(", ")));
    report
}

/// The listeners obtained for one port, with the record of what happened.
struct BoundPort {
    v6: Option<TcpListener>,
    v4: Option<TcpListener>,
    binds: PortBinds,
}

/// Claim both address families for one port.
///
/// IPv6 goes first and is always retried: on a dual-stack host its socket claims
/// the IPv4 address too, so binding IPv4 first would cost the IPv6 listener.
///
/// The IPv4 bind is retried only when the IPv6 bind failed, which is the one case
/// where IPv4 is certainly the only route left. Retrying it unconditionally would
/// spend the whole budget on every dual-stack start, where that bind is expected
/// to fail against refbox's own IPv6 socket.
async fn bind_port(label: &'static str, port: u16) -> BoundPort {
    let v6 = bind_with_retry(
        ("::", port),
        label,
        TCP_BIND_RETRY_BUDGET,
        TCP_BIND_RETRY_INITIAL,
    )
    .await;

    let v4 = if v6.is_ok() {
        TcpListener::bind(("0.0.0.0", port)).await
    } else {
        bind_with_retry(
            ("0.0.0.0", port),
            label,
            TCP_BIND_RETRY_BUDGET,
            TCP_BIND_RETRY_INITIAL,
        )
        .await
    };

    let binds = PortBinds {
        label,
        port,
        v6: v6.as_ref().map(|_| ()).map_err(|e| e.to_string()),
        v4: v4.as_ref().map(|_| ()).map_err(|e| e.to_string()),
    };

    BoundPort {
        v6: v6.ok(),
        v4: v4.ok(),
        binds,
    }
}

const ACCEPT_RETRY_INITIAL: Duration = Duration::from_millis(100);
const ACCEPT_RETRY_MAX: Duration = Duration::from_secs(5);
const ACCEPT_FAILURE_LOG_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Debug, PartialEq, Eq)]
enum AcceptFailureLog {
    /// First failure of a run: log it in full.
    First,
    /// At least `ACCEPT_FAILURE_LOG_INTERVAL` since the last line. The count is the
    /// failures since the last logged line, including this one.
    StillFailing { failed_since_last_line: u32 },
    /// Say nothing.
    Quiet,
}

/// An accept error that belongs to one caller (it hung up before it was let in)
/// says nothing about refbox's health, so it neither pauses the listeners nor
/// counts towards an [`AcceptBackoff`] run.
fn is_per_connection_accept_error(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        std::io::ErrorKind::ConnectionAborted
            | std::io::ErrorKind::ConnectionReset
            | std::io::ErrorKind::ConnectionRefused
    )
}

/// Decides how long the listener pauses after a failed accept, and when to log it.
/// A persistent error (such as running out of file handles) would otherwise spin a
/// core and roll the whole log.
struct AcceptBackoff {
    consecutive_failures: u32,
    unlogged_failures: u32,
    pause: Duration,
    last_line: Option<Instant>,
    last_failure: Option<Instant>,
}

impl AcceptBackoff {
    fn new() -> Self {
        Self {
            consecutive_failures: 0,
            unlogged_failures: 0,
            pause: ACCEPT_RETRY_INITIAL,
            last_line: None,
            last_failure: None,
        }
    }

    /// Record a failure at `now`; returns how long to pause and what to log.
    fn on_failure(&mut self, now: Instant) -> (Duration, AcceptFailureLog) {
        // When the waiting caller stays queued (as when file handles run out), a
        // persistent fault fails again within one pause (at most
        // `ACCEPT_RETRY_MAX`), so failures this far apart are separate one-off
        // incidents: start a new run rather than escalate an old one.
        let gap_ends_run = self
            .last_failure
            .is_some_and(|prev| now.saturating_duration_since(prev) >= ACCEPT_FAILURE_LOG_INTERVAL);
        if gap_ends_run {
            *self = Self::new();
        }
        self.last_failure = Some(now);

        self.consecutive_failures = self.consecutive_failures.saturating_add(1);

        let pause = if self.consecutive_failures == 1 {
            ACCEPT_RETRY_INITIAL
        } else {
            (self.pause * 2).min(ACCEPT_RETRY_MAX)
        };
        self.pause = pause;

        let log = match self.last_line {
            None => {
                self.unlogged_failures = 0;
                self.last_line = Some(now);
                AcceptFailureLog::First
            }
            Some(last) => {
                self.unlogged_failures = self.unlogged_failures.saturating_add(1);
                if now.saturating_duration_since(last) >= ACCEPT_FAILURE_LOG_INTERVAL {
                    let failed_since_last_line = self.unlogged_failures;
                    self.unlogged_failures = 0;
                    self.last_line = Some(now);
                    AcceptFailureLog::StillFailing {
                        failed_since_last_line,
                    }
                } else {
                    AcceptFailureLog::Quiet
                }
            }
        };

        (pause, log)
    }

    /// Record a success; `Some(total failures in the run)` if this ends a run, else
    /// `None`. Resets the rule.
    fn on_success(&mut self) -> Option<u32> {
        let total = self.consecutive_failures;
        *self = Self::new();
        if total > 0 { Some(total) } else { None }
    }
}

async fn listener_loop(tx: mpsc::Sender<ServerMessage>, binary_port: u16, json_port: u16) {
    info!("Starting Listeners for JSON (port {json_port}) and binary (port {binary_port})");

    // On some OSs, we must separately listen on IPv4, but on other OSs that
    // isn't allowed. Rather than trying to work out which this is — a runtime
    // kernel setting that four attempts at inferring all got wrong — each port
    // is claimed on both families and the log simply says which listeners were
    // created and what the system said about any that were not.
    //
    // The two ports are independent, so claim them at the same time: a contested
    // port can spend its retry budget, and running the ports in sequence would
    // add those budgets together before anything at all is reported.
    let (
        BoundPort {
            v6: binary_listener_v6,
            v4: binary_listener_v4,
            binds: binary_binds,
        },
        BoundPort {
            v6: json_listener_v6,
            v4: json_listener_v4,
            binds: json_binds,
        },
    ) = tokio::join!(
        bind_port("binary", binary_port),
        bind_port("JSON", json_port)
    );

    let report = bind_report(&[binary_binds, json_binds]);
    for message in &report.errors {
        error!("{message}");
    }
    for message in &report.notes {
        info!("{message}");
    }
    if let Some(started) = &report.started {
        info!("{started}");
    }

    let mut backoff = AcceptBackoff::new();
    loop {
        type ListenResult = std::io::Result<(TcpStream, SocketAddr)>;

        fn create_future<'a>(
            listener: Option<&'a TcpListener>,
        ) -> Pin<Box<dyn Future<Output = ListenResult> + Send + 'a>> {
            if let Some(listener) = listener {
                Box::pin(listener.accept())
            } else {
                Box::pin(iced::futures::future::pending())
            }
        }

        let binary_v6_future = create_future(binary_listener_v6.as_ref());
        let json_v6_future = create_future(json_listener_v6.as_ref());
        let binary_v4_future = create_future(binary_listener_v4.as_ref());
        let json_v4_future = create_future(json_listener_v4.as_ref());

        let (conn, send_type) = select! {
            conn = binary_v4_future => (conn, SendType::Binary),
            conn = json_v4_future => (conn, SendType::Json),
            conn = binary_v6_future => (conn, SendType::Binary),
            conn = json_v6_future => (conn, SendType::Json),
        };

        match conn {
            Ok((stream, addr)) => {
                if let Some(failed) = backoff.on_success() {
                    info!("Accepting connections again after {failed} failed attempt(s)");
                }
                match send_type {
                    SendType::Binary => info!("New Binary connection from {addr:?}"),
                    SendType::Json => info!("New JSON connection from {addr:?}"),
                }
                tx.send(ServerMessage::NewConnection(send_type, stream))
                    .await
                    .unwrap();
            }
            Err(e) => {
                let log_in_full = |e: &io::Error| match send_type {
                    SendType::Binary => error!("Failed to accept a binary connection: {e}"),
                    SendType::Json => error!("Failed to accept a JSON connection: {e}"),
                };
                if is_per_connection_accept_error(&e) {
                    log_in_full(&e);
                    continue;
                }
                let (pause, log) = backoff.on_failure(Instant::now());
                match log {
                    AcceptFailureLog::First => log_in_full(&e),
                    AcceptFailureLog::StillFailing {
                        failed_since_last_line,
                    } => {
                        let kind = match send_type {
                            SendType::Binary => "binary",
                            SendType::Json => "JSON",
                        };
                        error!(
                            "Still failing to accept connections: {failed_since_last_line} \
                             failed attempt(s) since the last report; latest ({kind}): {e}"
                        );
                    }
                    AcceptFailureLog::Quiet => {}
                }
                sleep(pause).await;
            }
        }
    }
}

enum FlashEnd {
    Never(core::future::Pending<()>),
    Time(Pin<Box<tokio::time::Sleep>>),
}

impl Future for FlashEnd {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        match *self {
            Self::Never(ref mut pend) => pend.poll(cx),
            Self::Time(ref mut slp) => slp.poll(cx),
        }
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use crate::sim_frame::{FrontDisplayLayout, SimFrame};
    use more_asserts::*;
    use std::io::ErrorKind;
    use tokio::io::AsyncReadExt;
    use uwh_common::{
        bundles::{BlackWhiteBundle, OptColorBundle},
        game_snapshot::{GamePeriod, Infraction, InfractionSnapshot, PenaltySnapshot, PenaltyTime},
        uwhportal::schedule::EventId,
    };

    const BINARY_PORT: u16 = 12345;
    const JSON_PORT: u16 = 12346;
    const MAX_CONN_FAILS: usize = 20;

    #[tokio::test]
    async fn test_update_sender() {
        let update_sender = UpdateSender::new(
            vec![],
            BINARY_PORT,
            JSON_PORT,
            false,
            false,
            FrontDisplayLayout::Default,
        );

        let mut binary_conn;
        let mut fail_count = 0;
        loop {
            match TcpStream::connect(("localhost", BINARY_PORT)).await {
                Ok(stream) => {
                    binary_conn = stream;
                    break;
                }
                Err(e) => {
                    if e.kind() == ErrorKind::ConnectionRefused {
                        assert_le!(fail_count, MAX_CONN_FAILS);
                        fail_count += 1;
                    } else {
                        panic!("Unexpected connection error: {e:?}");
                    }
                }
            };
        }

        let mut json_conn;
        let mut fail_count = 0;
        loop {
            match TcpStream::connect(("localhost", JSON_PORT)).await {
                Ok(stream) => {
                    json_conn = stream;
                    break;
                }
                Err(e) => {
                    if e.kind() == ErrorKind::ConnectionRefused {
                        assert_le!(fail_count, MAX_CONN_FAILS);
                        fail_count += 1;
                    } else {
                        panic!("Unexpected connection error: {e:?}");
                    }
                }
            };
        }

        // Make a third connection to the binary port to ensure that the server has processed the first two
        println!("Connecting to server on binary port");
        let mut fail_count = 0;
        loop {
            match TcpStream::connect(("localhost", BINARY_PORT)).await {
                Ok(_) => {
                    break;
                }
                Err(e) => {
                    if e.kind() == ErrorKind::ConnectionRefused {
                        assert_le!(fail_count, MAX_CONN_FAILS);
                        fail_count += 1;
                    } else {
                        panic!("Unexpected connection error: {e:?}");
                    }
                }
            };
        }

        let white_on_right = false;
        let brightness = Brightness::Low;
        let flash = false;
        let beep_test = false;
        let snapshot = GameSnapshot {
            current_period: GamePeriod::FirstHalf,
            secs_in_period: 897,
            timeout: None,
            scores: BlackWhiteBundle { black: 2, white: 3 },
            penalties: BlackWhiteBundle {
                black: vec![
                    PenaltySnapshot {
                        time: PenaltyTime::Seconds(57),
                        player_number: 3,
                        infraction: Infraction::Unknown,
                    },
                    PenaltySnapshot {
                        time: PenaltyTime::Seconds(117),
                        player_number: 6,
                        infraction: Infraction::DelayOfGame,
                    },
                ],
                white: vec![
                    PenaltySnapshot {
                        time: PenaltyTime::Seconds(297),
                        player_number: 12,
                        infraction: Infraction::FalseStart,
                    },
                    PenaltySnapshot {
                        time: PenaltyTime::TotalDismissal,
                        player_number: 15,
                        infraction: Infraction::FreeArm,
                    },
                ],
            },
            warnings: BlackWhiteBundle {
                black: vec![
                    InfractionSnapshot {
                        infraction: Infraction::Obstruction,
                        player_number: Some(3),
                    },
                    InfractionSnapshot {
                        infraction: Infraction::OutOfBounds,
                        player_number: Some(6),
                    },
                ],
                white: vec![
                    InfractionSnapshot {
                        infraction: Infraction::DelayOfGame,
                        player_number: Some(12),
                    },
                    InfractionSnapshot {
                        infraction: Infraction::StickInfringement,
                        player_number: None,
                    },
                ],
            },
            fouls: OptColorBundle {
                black: vec![
                    InfractionSnapshot {
                        infraction: Infraction::Obstruction,
                        player_number: Some(3),
                    },
                    InfractionSnapshot {
                        infraction: Infraction::OutOfBounds,
                        player_number: Some(6),
                    },
                ],
                white: vec![
                    InfractionSnapshot {
                        infraction: Infraction::DelayOfGame,
                        player_number: Some(12),
                    },
                    InfractionSnapshot {
                        infraction: Infraction::StickInfringement,
                        player_number: None,
                    },
                ],
                equal: vec![
                    InfractionSnapshot {
                        infraction: Infraction::DelayOfGame,
                        player_number: None,
                    },
                    InfractionSnapshot {
                        infraction: Infraction::StickInfringement,
                        player_number: None,
                    },
                ],
            },
            is_old_game: true,
            game_number: "26".to_string(),
            next_game_number: "28".to_string(),
            event_id: Some(EventId::from_partial("1-A")),
            portal_base_url: Some("https://api.dev.uwhportal.com".to_string()),
            recent_goal: None,
            next_period_len_secs: Some(180),
            conf_pause_time: None,
        };

        let json_expected = serde_json::to_string(&snapshot).unwrap().into_bytes();

        let binary_expected = Vec::from(
            SimFrame {
                layout: FrontDisplayLayout::Default,
                data: TransmittedData {
                    white_on_right,
                    brightness,
                    flash,
                    beep_test,
                    snapshot: snapshot.clone().into(),
                },
            }
            .encode()
            .unwrap(),
        );

        update_sender
            .send_snapshot(snapshot, white_on_right, brightness)
            .unwrap();

        let expected_binary_bytes = binary_expected.len();
        let mut binary_result = vec![0u8; expected_binary_bytes];
        let mut binary_read_so_far = 0;

        let expected_json_bytes = json_expected.len();
        let mut json_result = vec![0u8; expected_json_bytes];
        let mut json_read_so_far = 0;

        while json_read_so_far < expected_json_bytes || binary_read_so_far < expected_binary_bytes {
            select! {
                bytes = binary_conn.read(&mut binary_result[binary_read_so_far..]) => {
                    binary_read_so_far += bytes.unwrap();
                }
                bytes = json_conn.read(&mut json_result[json_read_so_far..]) => {
                    json_read_so_far += bytes.unwrap();
                }
            }
        }

        assert_eq!(expected_json_bytes, json_read_so_far);
        assert_eq!(json_expected, json_result);

        assert_eq!(expected_binary_bytes, binary_read_so_far);
        assert_eq!(binary_expected, binary_result);
    }

    // When UpdateSender is constructed with beep_test=true, the binary frames
    // it emits carry `beep_test == true` so the LED panel renderer hides one
    // score column. See
    // docs/superpowers/specs/2026-05-21-beep-test-led-panel-score-hiding-design.md.
    #[tokio::test]
    async fn binary_port_emits_beep_test_flag_when_constructed_in_beep_test_mode() {
        const BT_BINARY_PORT: u16 = 12347;
        const BT_JSON_PORT: u16 = 12348;

        let update_sender = UpdateSender::new(
            vec![],
            BT_BINARY_PORT,
            BT_JSON_PORT,
            false,
            /* beep_test */ true,
            FrontDisplayLayout::Default,
        );

        let mut binary_conn;
        let mut fail_count = 0;
        loop {
            match TcpStream::connect(("localhost", BT_BINARY_PORT)).await {
                Ok(stream) => {
                    binary_conn = stream;
                    break;
                }
                Err(e) => {
                    if e.kind() == ErrorKind::ConnectionRefused {
                        assert_le!(fail_count, MAX_CONN_FAILS);
                        fail_count += 1;
                    } else {
                        panic!("Unexpected connection error: {e:?}");
                    }
                }
            };
        }

        // Sync barrier — mirrors the existing test. Opens a second binary
        // connection (then drops it) so the server has demonstrably
        // processed the first NewConnection message before we call
        // send_snapshot. Without this, send_snapshot can arrive while
        // has_binary == false and the server emits an empty binary frame.
        let mut fail_count = 0;
        loop {
            match TcpStream::connect(("localhost", BT_BINARY_PORT)).await {
                Ok(_) => break,
                Err(e) => {
                    if e.kind() == ErrorKind::ConnectionRefused {
                        assert_le!(fail_count, MAX_CONN_FAILS);
                        fail_count += 1;
                    } else {
                        panic!("Unexpected connection error: {e:?}");
                    }
                }
            };
        }

        let snapshot = GameSnapshot {
            current_period: GamePeriod::FirstHalf,
            secs_in_period: 30,
            timeout: None,
            scores: BlackWhiteBundle { black: 0, white: 0 },
            penalties: BlackWhiteBundle {
                black: vec![],
                white: vec![],
            },
            warnings: BlackWhiteBundle {
                black: vec![],
                white: vec![],
            },
            fouls: OptColorBundle {
                black: vec![],
                white: vec![],
                equal: vec![],
            },
            is_old_game: false,
            game_number: "1".to_string(),
            next_game_number: "2".to_string(),
            event_id: None,
            portal_base_url: None,
            recent_goal: None,
            next_period_len_secs: None,
            conf_pause_time: None,
        };

        let binary_expected = Vec::from(
            SimFrame {
                layout: FrontDisplayLayout::Default,
                data: TransmittedData {
                    white_on_right: false,
                    brightness: Brightness::Low,
                    flash: false,
                    beep_test: true,
                    snapshot: snapshot.clone().into(),
                },
            }
            .encode()
            .unwrap(),
        );

        update_sender
            .send_snapshot(snapshot, false, Brightness::Low)
            .unwrap();

        let expected_binary_bytes = binary_expected.len();
        let mut binary_result = vec![0u8; expected_binary_bytes];
        let mut binary_read_so_far = 0;

        while binary_read_so_far < expected_binary_bytes {
            let n = binary_conn
                .read(&mut binary_result[binary_read_so_far..])
                .await
                .unwrap();
            assert_ne!(n, 0, "binary port closed unexpectedly");
            binary_read_so_far += n;
        }

        assert_eq!(expected_binary_bytes, binary_read_so_far);
        assert_eq!(binary_expected, binary_result);
    }

    #[test]
    fn error_formatter_preserves_full_vs_closed_variant() {
        // Treating Full as Closed tears down a live panel-sim TCP
        // connection whenever the worker briefly can't keep up — root
        // cause of the v0.4.1 Windows + BeepTest sim regression.
        let full: TrySendError<i32> = TrySendError::Full(42);
        let closed: TrySendError<i32> = TrySendError::Closed(99);
        assert!(matches!(error_formatter(full), TrySendError::Full(_)));
        assert!(matches!(error_formatter(closed), TrySendError::Closed(_)));
    }

    #[test]
    fn show_countdown_off_hides_final_under_10s_not_at_10s() {
        // "Show countdown for last 10 seconds" = OFF (hide_time = true): during
        // the last <10s of a pre-game break the displayed time switches to the
        // upcoming period length instead of the live countdown. The window is 10s
        // (it was 15s before v0.4.x); this guards the threshold against drift.
        let (_tx, rx) = mpsc::channel(1);
        let mut server = Server::new(rx, vec![], true, false, FrontDisplayLayout::Default);
        let snap = |secs| GameSnapshot {
            current_period: GamePeriod::BetweenGames,
            secs_in_period: secs,
            next_period_len_secs: Some(900),
            ..Default::default()
        };
        // 9s left -> hidden: shows the 900s (15:00) upcoming period length.
        server.encode(snap(9));
        assert_eq!(server.snapshot.secs_in_period, 900);
        // Exactly 10s left -> still the live countdown (threshold is `< 10`).
        server.encode(snap(10));
        assert_eq!(server.snapshot.secs_in_period, 10);
    }

    #[test]
    fn hide_time_pre_sudden_death_shows_the_sudden_death_maximum() {
        // With a sudden death maximum, the break before it hides its last seconds
        // behind the coming period's length, like every other timed break. Without
        // one, the coming period has no length and the panel shows 0:00.
        let (_tx, rx) = mpsc::channel(1);
        let mut server = Server::new(rx, vec![], true, false, FrontDisplayLayout::Default);
        let snap = |next| GameSnapshot {
            current_period: GamePeriod::PreSuddenDeath,
            secs_in_period: 5,
            next_period_len_secs: next,
            ..Default::default()
        };
        server.encode(snap(Some(300)));
        assert_eq!(server.snapshot.secs_in_period, 300);
        server.encode(snap(None));
        assert_eq!(server.snapshot.secs_in_period, 0);
    }

    #[test]
    fn show_countdown_on_never_hides_final_seconds() {
        // hide_time = false ("show countdown" = ON): the live countdown is always
        // shown, even in the final seconds of a pre-game break.
        let (_tx, rx) = mpsc::channel(1);
        let mut server = Server::new(rx, vec![], false, false, FrontDisplayLayout::Default);
        server.encode(GameSnapshot {
            current_period: GamePeriod::BetweenGames,
            secs_in_period: 3,
            next_period_len_secs: Some(900),
            ..Default::default()
        });
        assert_eq!(server.snapshot.secs_in_period, 3);
    }

    #[tokio::test]
    async fn open_serial_ports_keeps_failed_port_for_retry() {
        let bad = tokio_serial::new("/dev/refbox_nonexistent_test_port", 115200);
        let opened = open_serial_ports(vec![bad]);
        assert_eq!(
            opened.len(),
            1,
            "an unopenable port must be kept for retry, not dropped"
        );
        assert!(opened[0].1.is_none(), "an unopenable port has no stream");
    }

    #[tokio::test]
    async fn server_keeps_a_worker_for_a_failed_port() {
        let (_tx, rx) = mpsc::channel(1);
        let bad = tokio_serial::new("/dev/refbox_nonexistent_test_port", 115200);
        let server = Server::new(
            rx,
            vec![(bad, None)],
            false,
            false,
            FrontDisplayLayout::Default,
        );
        assert_eq!(
            server.senders.len(),
            1,
            "a port that failed at startup must still get a worker"
        );
    }

    #[tokio::test]
    async fn open_serial_ports_empty_input_is_empty() {
        let opened = open_serial_ports(Vec::new());
        assert!(opened.is_empty());
    }

    #[test]
    fn transient_serial_error_retries_busy_but_not_absent() {
        use tokio_serial::{Error as SerialError, ErrorKind as SerialErrorKind};
        // A port held under the kernel's exclusive lock during a restart fails
        // with EBUSY, which serialport maps to `Unknown` (raw errno dropped) --
        // this is the case we must retry.
        let busy_exclusive = SerialError::new(SerialErrorKind::Unknown, "EBUSY: resource busy");
        assert!(is_transient_serial_error(&busy_exclusive));
        // A permission-class momentary failure is also retried.
        let busy_perm = SerialError::new(
            SerialErrorKind::Io(std::io::ErrorKind::PermissionDenied),
            "busy",
        );
        assert!(is_transient_serial_error(&busy_perm));
        // An absent device (nonexistent path -> NotFound) skips immediately.
        let absent = SerialError::new(
            SerialErrorKind::Io(std::io::ErrorKind::NotFound),
            "no such file",
        );
        assert!(!is_transient_serial_error(&absent));
    }

    #[test]
    fn transient_bind_error_only_for_addr_in_use() {
        assert!(is_transient_bind_error(&std::io::Error::from(
            std::io::ErrorKind::AddrInUse
        )));
        assert!(!is_transient_bind_error(&std::io::Error::from(
            std::io::ErrorKind::PermissionDenied
        )));
    }

    #[tokio::test]
    async fn bind_with_retry_gives_up_on_held_port_within_budget() {
        // Hold an ephemeral port, then try to bind it again: the second bind
        // fails AddrInUse, so bind_with_retry must retry then give up, returning
        // the error within roughly its budget — never hang or panic.
        let held = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = held.local_addr().unwrap().port();
        let start = Instant::now();
        let result = bind_with_retry(
            ("127.0.0.1", port),
            "test",
            Duration::from_millis(150),
            Duration::from_millis(50),
        )
        .await;
        assert!(
            result.is_err(),
            "a held port must yield an error, not a listener"
        );
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "must give up within roughly the budget"
        );
    }

    #[tokio::test]
    async fn bind_with_retry_claims_a_port_the_holder_releases_mid_budget() {
        // The restart-overlap case: the exiting process still holds the port
        // when the new one starts, then lets go. The retry must ride that out.
        let held = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = held.local_addr().unwrap().port();
        task::spawn(async move {
            sleep(Duration::from_millis(150)).await;
            drop(held);
        });
        let result = bind_with_retry(
            ("127.0.0.1", port),
            "test",
            Duration::from_millis(2000),
            Duration::from_millis(50),
        )
        .await;
        assert!(
            result.is_ok(),
            "a port released within the budget must be claimed, not given up on"
        );
    }

    /// `bind_port` owns the family ordering and decides whether the IPv4 bind is
    /// worth a retry budget. A free port must cost neither.
    #[tokio::test]
    async fn bind_port_claims_a_free_port_without_spending_a_retry_budget() {
        // No usable IPv6 stack (containers, ipv6.disable=1) means there is
        // nothing here to check; that is the environment, not a defect.
        let Ok(scout) = TcpListener::bind(("::", 0)).await else {
            return;
        };
        let port = scout.local_addr().unwrap().port();
        drop(scout);

        let start = Instant::now();
        let bound = bind_port("test", port).await;

        // The port is released before it is re-claimed, so another process can
        // take it in between. That is a lost race, not a failure of bind_port.
        if bound.v6.is_none() {
            return;
        }
        assert!(
            bound.binds.is_live(),
            "a free port must end up with a listener"
        );
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "a free port must not spend a retry budget on either family"
        );
    }

    /// One port's bind outcome, in the terms `bind_report` judges.
    fn port_binds(label: &'static str, port: u16, v6: bool, v4: bool) -> PortBinds {
        let taken = || Err("Address already in use (os error 98)".to_string());
        PortBinds {
            label,
            port,
            v6: if v6 { Ok(()) } else { taken() },
            v4: if v4 { Ok(()) } else { taken() },
        }
    }

    /// Both families created on both ports: nothing to report but the summary.
    #[test]
    fn bind_report_lists_every_listener_that_was_created() {
        let report = bind_report(&[
            port_binds("binary", 8001, true, true),
            port_binds("JSON", 8000, true, true),
        ]);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert!(report.notes.is_empty(), "{:?}", report.notes);
        assert_eq!(
            report.started.as_deref(),
            Some("Listeners started: binary port 8001 (IPv6, IPv4), JSON port 8000 (IPv6, IPv4)")
        );
    }

    /// The common case on Linux and the Pi, where the IPv6 listener already
    /// serves IPv4. It is stated, never called a failure — refbox does not know
    /// whether it is one, and a false alarm on every start would train the
    /// operator to ignore the log.
    #[test]
    fn bind_report_notes_a_missing_ipv4_listener_without_calling_it_a_failure() {
        let report = bind_report(&[port_binds("JSON", 8000, true, false)]);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.notes.len(), 1, "{:?}", report.notes);
        assert!(
            report.notes[0].contains("If an IPv4 client cannot connect"),
            "the note must tell the operator what to check: {}",
            report.notes[0]
        );
        assert!(
            report.notes[0].contains("Address already in use (os error 98)"),
            "and carry what the system said: {}",
            report.notes[0]
        );
        assert_eq!(
            report.started.as_deref(),
            Some("Listeners started: JSON port 8000 (IPv6)")
        );
    }

    /// The ordinary Linux/Pi start: both ports miss their separate IPv4 listener
    /// for the same reason, and that must be one line, not one per port.
    #[test]
    fn bind_report_groups_ports_that_are_missing_a_listener_for_the_same_reason() {
        let report = bind_report(&[
            port_binds("binary", 8001, true, false),
            port_binds("JSON", 8000, true, false),
        ]);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(
            report.notes.len(),
            1,
            "one reason, so one line: {:?}",
            report.notes
        );
        assert!(
            report.notes[0].contains("binary port 8001, JSON port 8000"),
            "{}",
            report.notes[0]
        );
    }

    /// The mirror case, on a host with IPv6 disabled.
    #[test]
    fn bind_report_notes_a_missing_ipv6_listener_without_calling_it_a_failure() {
        let report = bind_report(&[port_binds("JSON", 8000, false, true)]);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.notes.len(), 1, "{:?}", report.notes);
        assert!(report.notes[0].contains("If an IPv6 client cannot connect"));
        assert_eq!(
            report.started.as_deref(),
            Some("Listeners started: JSON port 8000 (IPv4)")
        );
    }

    /// A port nothing could claim is named as an error, and the port that did
    /// come up is still reported.
    #[test]
    fn bind_report_names_a_port_that_got_no_listener() {
        let report = bind_report(&[
            port_binds("binary", 8001, false, false),
            port_binds("JSON", 8000, true, true),
        ]);
        assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
        assert!(report.errors[0].starts_with("No listener on binary port 8001:"));
        assert_eq!(
            report.started.as_deref(),
            Some("Listeners started: JSON port 8000 (IPv6, IPv4)")
        );
    }

    /// The bug this branch exists for: refbox logged "Listeners started" even
    /// when every bind had failed, so it looked healthy while serving nothing.
    #[test]
    fn bind_report_reports_nothing_started_when_every_bind_fails() {
        let report = bind_report(&[
            port_binds("binary", 8001, false, false),
            port_binds("JSON", 8000, false, false),
        ]);
        assert_eq!(report.errors.len(), 2, "{:?}", report.errors);
        assert_eq!(
            report.started, None,
            "nothing came up, so nothing may claim to have started"
        );
    }

    /// Two feeds on one port: the loser is told which feed took it, and the
    /// winner may be listed either side of it.
    #[test]
    fn bind_report_blames_the_winning_feed_wherever_it_is_listed() {
        for (first, second, expected) in [
            (
                port_binds("binary", 8000, true, true),
                port_binds("JSON", 8000, false, false),
                "the binary feed is configured on the same port",
            ),
            (
                port_binds("binary", 8000, false, false),
                port_binds("JSON", 8000, true, true),
                "the JSON feed is configured on the same port",
            ),
        ] {
            let report = bind_report(&[first, second]);
            assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
            assert!(
                report.errors[0].contains(expected),
                "expected {expected:?} in {}",
                report.errors[0]
            );
            assert!(
                report.errors[0].contains("Address already in use"),
                "the clash is named, but what the system said is still carried, so a \
                 failure that was not contention is not misdiagnosed as one: {}",
                report.errors[0]
            );
        }
    }

    /// Two feeds on one port that a *third party* holds: neither took it from
    /// the other, so neither may be blamed for it.
    #[test]
    fn bind_report_does_not_blame_the_other_feed_when_a_third_party_holds_the_port() {
        let report = bind_report(&[
            port_binds("binary", 8000, false, false),
            port_binds("JSON", 8000, false, false),
        ]);
        assert_eq!(report.errors.len(), 2, "{:?}", report.errors);
        for e in &report.errors {
            assert!(
                !e.contains("claimed it first"),
                "neither feed got the port, so neither took it from the other: {e}"
            );
            assert!(e.contains("Address already in use"), "{e}");
        }
    }

    /// Port 0 means "any free port", so two feeds both on 0 do not clash.
    #[test]
    fn bind_report_does_not_treat_two_ephemeral_ports_as_a_clash() {
        let report = bind_report(&[
            port_binds("binary", 0, true, true),
            port_binds("JSON", 0, true, true),
        ]);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
    }

    /// The message carries what the system said and never guesses a cause: a
    /// confident wrong guess sends the operator after a problem that isn't there.
    #[test]
    fn bind_report_quotes_the_system_error_instead_of_guessing_a_cause() {
        let report = bind_report(&[PortBinds {
            label: "JSON",
            port: 80,
            v6: Err("Permission denied (os error 13)".to_string()),
            v4: Err("Permission denied (os error 13)".to_string()),
        }]);
        assert!(
            report.errors[0].contains("Permission denied (os error 13)"),
            "{}",
            report.errors[0]
        );
        assert!(
            !report.errors[0].contains("probably"),
            "must not guess at a cause: {}",
            report.errors[0]
        );
    }

    #[test]
    fn pause_doubles_and_caps_at_five_seconds() {
        let t0 = Instant::now();
        let mut backoff = AcceptBackoff::new();
        for ms in [100, 200, 400, 800, 1600, 3200, 5000] {
            assert_eq!(backoff.on_failure(t0).0, Duration::from_millis(ms));
        }
        for _ in 0..100 {
            assert_eq!(backoff.on_failure(t0).0, Duration::from_secs(5));
        }
    }

    #[test]
    fn first_failure_logs_then_quiet() {
        let t0 = Instant::now();
        let mut backoff = AcceptBackoff::new();
        assert_eq!(backoff.on_failure(t0).1, AcceptFailureLog::First);
        for s in 1..60 {
            assert_eq!(
                backoff.on_failure(t0 + Duration::from_secs(s)).1,
                AcceptFailureLog::Quiet
            );
        }
    }

    #[test]
    fn reminder_at_sixty_seconds_counts_quiet_failures() {
        let t0 = Instant::now();
        let mut backoff = AcceptBackoff::new();
        assert_eq!(backoff.on_failure(t0).1, AcceptFailureLog::First);
        for s in [10, 20, 30] {
            assert_eq!(
                backoff.on_failure(t0 + Duration::from_secs(s)).1,
                AcceptFailureLog::Quiet
            );
        }
        assert_eq!(
            backoff
                .on_failure(t0 + Duration::from_secs(60) - Duration::from_millis(1))
                .1,
            AcceptFailureLog::Quiet
        );
        assert_eq!(
            backoff.on_failure(t0 + Duration::from_secs(60)).1,
            AcceptFailureLog::StillFailing {
                failed_since_last_line: 5
            }
        );
        assert_eq!(
            backoff.on_failure(t0 + Duration::from_secs(61)).1,
            AcceptFailureLog::Quiet
        );
        assert_eq!(
            backoff.on_failure(t0 + Duration::from_secs(120)).1,
            AcceptFailureLog::StillFailing {
                failed_since_last_line: 2
            }
        );
    }

    #[test]
    fn success_without_failures_reports_nothing() {
        let mut backoff = AcceptBackoff::new();
        assert_eq!(backoff.on_success(), None);
        assert_eq!(backoff.on_success(), None);
    }

    #[test]
    fn success_ends_run_with_total() {
        let t0 = Instant::now();
        let mut backoff = AcceptBackoff::new();
        for _ in 0..4 {
            backoff.on_failure(t0);
        }
        assert_eq!(backoff.on_success(), Some(4));
        assert_eq!(backoff.on_success(), None);
    }

    #[test]
    fn new_run_after_recovery_starts_over() {
        let t0 = Instant::now();
        let mut backoff = AcceptBackoff::new();
        for _ in 0..3 {
            backoff.on_failure(t0);
        }
        backoff.on_success();
        assert_eq!(
            backoff.on_failure(t0 + Duration::from_secs(5)),
            (ACCEPT_RETRY_INITIAL, AcceptFailureLog::First)
        );
    }

    #[test]
    fn a_failure_long_after_the_last_starts_a_new_run() {
        let t0 = Instant::now();
        let mut backoff = AcceptBackoff::new();
        backoff.on_failure(t0);
        backoff.on_failure(t0 + Duration::from_secs(1));
        // Just under the interval since the last failure: still the same run.
        assert_eq!(
            backoff.on_failure(t0 + Duration::from_secs(60)),
            (
                Duration::from_millis(400),
                AcceptFailureLog::StillFailing {
                    failed_since_last_line: 2
                }
            )
        );
        // A full interval of quiet since the last failure: a new incident.
        assert_eq!(
            backoff.on_failure(t0 + Duration::from_secs(120)),
            (ACCEPT_RETRY_INITIAL, AcceptFailureLog::First)
        );
        // Hours later, still a one-off: no escalated pause, logged in full.
        assert_eq!(
            backoff.on_failure(t0 + Duration::from_secs(4 * 3600)),
            (ACCEPT_RETRY_INITIAL, AcceptFailureLog::First)
        );
        assert_eq!(backoff.on_success(), Some(1));
    }

    #[test]
    fn only_caller_side_accept_errors_skip_the_backoff() {
        use std::io::{Error, ErrorKind};
        for kind in [
            ErrorKind::ConnectionAborted,
            ErrorKind::ConnectionReset,
            ErrorKind::ConnectionRefused,
        ] {
            assert!(is_per_connection_accept_error(&Error::from(kind)));
        }
        for kind in [
            ErrorKind::OutOfMemory,
            ErrorKind::PermissionDenied,
            ErrorKind::Other,
        ] {
            assert!(!is_per_connection_accept_error(&Error::from(kind)));
        }
        // EMFILE (24 on Unix only), the realistic persistent fault, must back off.
        #[cfg(unix)]
        assert!(!is_per_connection_accept_error(&Error::from_raw_os_error(
            24
        )));
    }

    // ---- Reconnecting serial worker -------------------------------------

    type Writes = std::sync::Arc<std::sync::Mutex<Vec<Vec<u8>>>>;

    /// A stand-in for the LED panel's serial port. Each write consumes one
    /// scripted outcome: `None` (or an empty script) accepts the whole buffer
    /// and records it; `Some(kind)` fails with that error kind.
    struct FakePort {
        writes: Writes,
        script: std::collections::VecDeque<Option<ErrorKind>>,
    }

    impl FakePort {
        fn new(script: Vec<Option<ErrorKind>>) -> (Self, Writes) {
            let writes = Writes::default();
            (
                FakePort {
                    writes: writes.clone(),
                    script: script.into(),
                },
                writes,
            )
        }
    }

    impl PanelPort for FakePort {
        fn try_write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            match self.script.pop_front() {
                Some(Some(kind)) => Err(std::io::Error::from(kind)),
                _ => {
                    self.writes.lock().unwrap().push(buf.to_vec());
                    Ok(buf.len())
                }
            }
        }
    }

    type OpenResults = std::sync::Arc<
        std::sync::Mutex<std::collections::VecDeque<Result<FakePort, tokio_serial::Error>>>,
    >;

    /// A fake opener: hands out the scripted results in order (failing with
    /// `NotFound` once they run out), counting calls and recording when each
    /// one happened.
    struct FakeOpener {
        results: OpenResults,
        calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        times: std::sync::Arc<std::sync::Mutex<Vec<Instant>>>,
    }

    impl FakeOpener {
        fn new(results: Vec<Result<FakePort, tokio_serial::Error>>) -> Self {
            FakeOpener {
                results: std::sync::Arc::new(std::sync::Mutex::new(results.into())),
                calls: Default::default(),
                times: Default::default(),
            }
        }

        fn opener(&self) -> impl FnMut() -> Result<FakePort, tokio_serial::Error> + Send + 'static {
            let results = self.results.clone();
            let calls = self.calls.clone();
            let times = self.times.clone();
            move || {
                calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                times.lock().unwrap().push(Instant::now());
                results
                    .lock()
                    .unwrap()
                    .pop_front()
                    .unwrap_or_else(|| Err(not_found()))
            }
        }

        fn calls(&self) -> usize {
            self.calls.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    fn not_found() -> tokio_serial::Error {
        tokio_serial::Error::new(
            tokio_serial::ErrorKind::Io(ErrorKind::NotFound),
            "no such file",
        )
    }

    fn panel_snapshot(secs: u16) -> SerialWorkerMessage {
        SerialWorkerMessage::NewSnapshot(
            GameSnapshotNoHeap {
                secs_in_period: secs,
                ..Default::default()
            },
            false,
            Brightness::Low,
        )
    }

    fn decode_write(bytes: &[u8]) -> TransmittedData {
        let arr: [u8; TransmittedData::ENCODED_LEN] = bytes.try_into().unwrap();
        TransmittedData::decode(&arr).unwrap()
    }

    fn spawn_worker(
        initial: Option<FakePort>,
        opener: &FakeOpener,
    ) -> (
        mpsc::Sender<SerialWorkerMessage>,
        JoinHandle<Result<(), WorkerError>>,
    ) {
        let (tx, rx) = mpsc::channel(WORKER_CHANNEL_LEN);
        let join = task::spawn(serial_worker_loop(rx, initial, opener.opener(), false));
        (tx, join)
    }

    #[tokio::test(start_paused = true)]
    async fn write_error_drops_port_and_reconnects() {
        let (first, first_writes) = FakePort::new(vec![None, None, Some(ErrorKind::Other)]);
        let (second, second_writes) = FakePort::new(vec![]);
        let opener = FakeOpener::new(vec![Ok(second)]);
        let (tx, _join) = spawn_worker(Some(first), &opener);
        tx.try_send(panel_snapshot(100)).unwrap();

        sleep(Duration::from_millis(2500)).await;

        assert_eq!(opener.calls(), 1, "one reopen after the write error");
        assert_eq!(first_writes.lock().unwrap().len(), 2);
        assert!(
            !second_writes.lock().unwrap().is_empty(),
            "the reopened port must receive writes"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn startup_failure_retries_until_open() {
        let (port, writes) = FakePort::new(vec![]);
        let opener = FakeOpener::new(vec![Err(not_found()), Err(not_found()), Ok(port)]);
        let start = Instant::now();
        let (tx, _join) = spawn_worker(None, &opener);
        tx.try_send(panel_snapshot(100)).unwrap();

        sleep(Duration::from_millis(6500)).await;

        assert_eq!(opener.calls(), 3);
        let first_call = opener.times.lock().unwrap()[0];
        assert_ge!(
            first_call - start,
            SERIAL_RECONNECT_INTERVAL,
            "the startup routine already tried once; the first retry waits"
        );
        assert!(
            !writes.lock().unwrap().is_empty(),
            "the opened port must receive writes"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn would_block_keeps_the_port() {
        let (port, writes) = FakePort::new(vec![Some(ErrorKind::WouldBlock)]);
        let opener = FakeOpener::new(vec![]);
        let (tx, _join) = spawn_worker(Some(port), &opener);
        tx.try_send(panel_snapshot(100)).unwrap();

        sleep(Duration::from_secs(3)).await;

        assert_eq!(opener.calls(), 0, "WouldBlock must not drop the port");
        assert_ge!(writes.lock().unwrap().len(), 25);
    }

    #[tokio::test(start_paused = true)]
    async fn flash_ends_while_disconnected() {
        let (first, _first_writes) = FakePort::new(vec![Some(ErrorKind::Other)]);
        let (second, second_writes) = FakePort::new(vec![]);
        let opener = FakeOpener::new(vec![Ok(second)]);
        let (tx, _join) = spawn_worker(Some(first), &opener);
        tx.try_send(panel_snapshot(100)).unwrap();
        tx.try_send(SerialWorkerMessage::TriggerFlash).unwrap();

        sleep(Duration::from_millis(2500)).await;

        assert_eq!(opener.calls(), 1);
        let writes = second_writes.lock().unwrap();
        assert!(!writes.is_empty(), "the reopened port must receive writes");
        assert!(
            !decode_write(&writes[0]).flash,
            "a flash that ran out while disconnected must not resume on reconnect"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn reconnect_sends_latest_snapshot() {
        let (port, writes) = FakePort::new(vec![]);
        let opener = FakeOpener::new(vec![Ok(port)]);
        let (tx, _join) = spawn_worker(None, &opener);

        let count = WORKER_CHANNEL_LEN + 2;
        for i in 0..count {
            let secs = if i + 1 == count { 777 } else { i as u16 };
            assert!(
                tx.try_send(panel_snapshot(secs)).is_ok(),
                "the worker must keep draining its channel while disconnected"
            );
            task::yield_now().await;
        }

        sleep(Duration::from_millis(2500)).await;

        assert_eq!(opener.calls(), 1);
        let writes = writes.lock().unwrap();
        assert!(!writes.is_empty(), "the opened port must receive writes");
        assert_eq!(decode_write(&writes[0]).snapshot.secs_in_period, 777);
    }

    #[tokio::test(start_paused = true)]
    async fn reconnect_attempts_are_spaced() {
        let opener = FakeOpener::new(vec![]);
        let (tx, _join) = spawn_worker(None, &opener);
        tx.try_send(panel_snapshot(100)).unwrap();

        sleep(Duration::from_secs(60)).await;

        let calls = opener.calls();
        assert!(
            (29..=31).contains(&calls),
            "expected about 30 reopen attempts in 60 s, got {calls}"
        );
    }

    // Pins the worker loop's own waiting (async timers, never a thread
    // sleep). It uses a fake opener, so it cannot see a blocking opener: the
    // real one is guarded by the comment in `add_serial_sender`.
    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn reconnect_never_blocks_the_runtime() {
        let opener = FakeOpener::new(vec![]);
        let (tx, _join) = spawn_worker(None, &opener);
        tx.try_send(panel_snapshot(100)).unwrap();

        let real_start = std::time::Instant::now();
        sleep(Duration::from_secs(60)).await;

        assert_ge!(opener.calls(), 29, "the worker must actually be retrying");
        assert_lt!(
            real_start.elapsed(),
            Duration::from_secs(1),
            "reconnect attempts must never block the async runtime"
        );
    }

    /// Counts how often the wrapped future is polled, so a test can tell a
    /// loop that is waiting from one that keeps waking itself up.
    struct PollCounter<F> {
        inner: Pin<Box<F>>,
        polls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }

    impl<F: Future> Future for PollCounter<F> {
        type Output = F::Output;

        fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
            self.polls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.inner.as_mut().poll(cx)
        }
    }

    // Moves time with `advance`, never `sleep`: paused time only moves by
    // itself when every task is waiting, so if the loop spins again a `sleep`
    // here would hang instead of failing.
    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn server_loop_rests_after_a_flash() {
        const YIELDS: usize = 100;

        let (tx, rx) = mpsc::channel(8);
        let server = Server::new(rx, vec![], false, false, FrontDisplayLayout::Default);
        let polls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let _join = task::spawn(PollCounter {
            inner: Box::pin(server.run_loop()),
            polls: polls.clone(),
        });

        tx.try_send(ServerMessage::TriggerFlash).unwrap();
        task::yield_now().await;
        assert_ge!(polls.load(std::sync::atomic::Ordering::SeqCst), 1);
        tokio::time::advance(FLASH_DURATION + Duration::from_millis(100)).await;

        let before = polls.load(std::sync::atomic::Ordering::SeqCst);
        for _ in 0..YIELDS {
            task::yield_now().await;
        }
        let extra = polls.load(std::sync::atomic::Ordering::SeqCst) - before;

        assert_lt!(
            extra,
            5,
            "the server loop must wait for a message once the flash has ended"
        );
    }

    #[tokio::test(flavor = "current_thread", start_paused = true)]
    async fn a_second_flash_still_starts_and_ends() {
        async fn next_flash(client: &mut tokio::io::DuplexStream) -> bool {
            let mut buf = [0u8; SimFrame::ENCODED_LEN];
            client.read_exact(&mut buf).await.unwrap();
            SimFrame::decode(&buf).unwrap().data.flash
        }

        fn snapshot() -> ServerMessage {
            ServerMessage::NewSnapshot(Box::default(), false, Brightness::Low)
        }

        let step = Duration::from_millis(200);
        assert_lt!(step, FLASH_DURATION);
        assert_gt!(step * 2, FLASH_DURATION);

        let (tx, rx) = mpsc::channel(8);
        let mut server = Server::new(rx, vec![], false, false, FrontDisplayLayout::Default);
        let (mut client, server_end) = tokio::io::duplex(4096);
        server.add_sender(SendType::Binary, server_end);
        let _join = task::spawn(server.run_loop());

        tx.try_send(ServerMessage::TriggerFlash).unwrap();
        assert!(next_flash(&mut client).await, "the first flash starts");

        tokio::time::advance(step).await;
        tx.try_send(ServerMessage::TriggerFlash).unwrap();
        assert!(next_flash(&mut client).await);

        tokio::time::advance(step).await;
        tx.try_send(snapshot()).unwrap();
        assert!(
            next_flash(&mut client).await,
            "a trigger during a flash restarts its time"
        );

        tokio::time::advance(step).await;
        task::yield_now().await;
        tx.try_send(snapshot()).unwrap();
        assert!(!next_flash(&mut client).await, "the flash ends");

        tx.try_send(ServerMessage::TriggerFlash).unwrap();
        assert!(
            next_flash(&mut client).await,
            "a later flash still starts after one has ended"
        );

        tokio::time::advance(step * 2).await;
        task::yield_now().await;
        tx.try_send(snapshot()).unwrap();
        assert!(!next_flash(&mut client).await, "the later flash ends too");
    }
}
