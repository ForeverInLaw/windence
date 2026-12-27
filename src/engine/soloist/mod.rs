//! Plays through Soloist, Spotify's own player without a window. Windence runs
//! it in the background and controls it over a local WebSocket.

mod deck;
mod protocol;
mod setup;
mod sign_in;
#[cfg(test)]
mod tests;

use std::{
    path::Path,
    process::{ExitStatus, Stdio},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context as _, Result, anyhow};
use futures::{SinkExt as _, StreamExt as _};
use tokio::{
    net::{TcpListener, TcpStream},
    process::Child,
    sync::{
        mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
        watch,
    },
    task::{JoinHandle, JoinSet},
};
use tokio_tungstenite::{WebSocketStream, tungstenite::Message as Frame};

use self::sign_in::Said;
use self::{
    deck::{Deck, Step},
    protocol::{Clock, Message},
};
pub use self::{
    setup::{Installation, valid_key},
    sign_in::{Account, CodeRequest, SignIn},
};
use super::EngineEvent;

/// The name under which Soloist shows up in the Spotify app.
const DEVICE_NAME: &str = "Windence";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const TICK: Duration = Duration::from_millis(250);
/// How long the program may take to end.
const EXIT_TIMEOUT: Duration = Duration::from_secs(2);
/// The exit code of a build past its 90 days.
const EXPIRED: i32 = 10;

enum Order {
    Load {
        uri: String,
        playing: bool,
        position_ms: u32,
    },
    Play,
    Pause,
    Seek(u32),
    SetVolume(u8),
    Stop,
    GiveUp,
    Report(UnboundedSender<EngineEvent>),
    Quit,
}

/// A handle to the task that runs Soloist. The program ends with the last one.
#[derive(Clone)]
pub struct SoloistEngine {
    orders: UnboundedSender<Order>,
    sign_in: watch::Receiver<SignIn>,
}

impl SoloistEngine {
    /// Starts the program right away, so that it can be chosen in the Spotify
    /// app before anything is played.
    pub(super) fn start(installation: Installation, account: Account) -> Self {
        Self::run(Source::Installed(installation, account))
    }

    fn run(source: Source) -> Self {
        let (orders, received) = unbounded_channel();
        let (tell_sign_in, sign_in) = watch::channel(SignIn::default());
        tokio::spawn(run(source, received, tell_sign_in));
        Self { orders, sign_in }
    }

    pub(crate) fn sign_in(&self) -> watch::Receiver<SignIn> {
        self.sign_in.clone()
    }

    /// Ends the program for good and waits until it has let go of its files.
    pub(crate) async fn quit(&self) {
        self.order(Order::Quit);
        self.orders.closed().await;
    }

    pub(crate) fn has_quit(&self) -> bool {
        self.orders.is_closed()
    }

    pub(super) fn load(&self, uri: String, playing: bool, position_ms: u32) {
        self.order(Order::Load {
            uri,
            playing,
            position_ms,
        });
    }

    pub(super) fn play(&self) {
        self.order(Order::Play);
    }

    pub(super) fn pause(&self) {
        self.order(Order::Pause);
    }

    pub(super) fn seek(&self, position_ms: u32) {
        self.order(Order::Seek(position_ms));
    }

    pub(super) fn set_volume(&self, volume: f32) {
        self.order(Order::SetVolume((volume.clamp(0., 1.) * 100.).round() as u8));
    }

    pub(super) fn stop(&self) {
        self.order(Order::Stop);
    }

    pub(super) fn give_up(&self) {
        self.order(Order::GiveUp);
    }

    /// Reports from after the orders given so far.
    pub(super) fn events(&self) -> UnboundedReceiver<EngineEvent> {
        let (reports, events) = unbounded_channel();
        self.order(Order::Report(reports));
        events
    }

    fn order(&self, order: Order) {
        // Fails only after `quit`, when there is nothing left to obey it.
        let _ = self.orders.send(order);
    }
}

/// Where Soloist comes from.
#[derive(Clone)]
enum Source {
    Installed(Installation, Account),
    /// One that already listens on this local port.
    #[cfg(test)]
    Port(u16),
}

/// A running Soloist and the connection to it. Dropping it ends the program.
struct Link {
    socket: WebSocketStream<TcpStream>,
    program: Option<Program>,
    clock: Clock,
    /// The attempt to sign Soloist in, empty once it is over.
    signing_in: JoinSet<Result<()>>,
}

struct Program {
    child: Child,
    #[cfg(target_os = "windows")]
    _job: job::Job,
}

impl Link {
    async fn open(source: Source) -> Result<Self> {
        let mut signing_in = JoinSet::new();
        let (port, mut program) = match source {
            Source::Installed(installation, account) => {
                // Soloist can pick a port itself, but the format of the file
                // it writes the number to is not documented.
                let port = TcpListener::bind("127.0.0.1:0").await?.local_addr()?.port();
                let (tell, said) = unbounded_channel();
                let program = Program::start(&installation, port, tell)?;
                signing_in.spawn(sign_in::sign_in(said, account));
                (port, Some(program))
            }
            #[cfg(test)]
            Source::Port(port) => (port, None),
        };
        let deadline = Instant::now() + CONNECT_TIMEOUT;
        loop {
            if let Some(program) = &mut program
                && let Some(status) = program.child.try_wait()?
            {
                return Err(anyhow!(exit_reason(status, true)));
            }
            match connect(port).await {
                Ok(socket) => {
                    return Ok(Self {
                        socket,
                        program,
                        clock: Clock::default(),
                        signing_in,
                    });
                }
                Err(error) if Instant::now() >= deadline => {
                    return Err(error).context("Soloist does not answer");
                }
                Err(_) => tokio::time::sleep(TICK).await,
            }
        }
    }

    /// The next message, or `None` once the connection is gone.
    async fn receive(&mut self) -> Option<Message> {
        loop {
            let frame = tokio::select! {
                frame = self.socket.next() => frame?,
                _ = exited(&mut self.program) => return None,
            };
            match frame {
                Ok(Frame::Text(text)) => match serde_json::from_str(&text) {
                    Ok(mut message) => {
                        let unix = SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .unwrap_or_default();
                        self.clock.update(&mut message, unix.as_secs_f64() * 1_000.);
                        return Some(message);
                    }
                    Err(error) => log::warn!("soloist: unreadable message: {error}"),
                },
                Ok(Frame::Close(_)) => return None,
                Ok(_) => {}
                Err(error) => {
                    log::warn!("soloist: {error}");
                    return None;
                }
            }
        }
    }

    /// Why the connection is gone. When the program ends, the socket often
    /// breaks a moment before the exit shows, so this waits a little. It must
    /// not be raced against a timer: starting over would start the wait over.
    async fn why_lost(&mut self) -> &'static str {
        match tokio::time::timeout(EXIT_TIMEOUT, exited(&mut self.program)).await {
            Ok(Ok(status)) => exit_reason(status, false),
            _ => "The connection to Soloist was lost",
        }
    }

    /// How far the sign-in is, going by what Soloist says about it.
    fn sign_in(&mut self, signed_in: Option<bool>) -> SignIn {
        while let Some(ended) = self.signing_in.try_join_next() {
            if let Ok(Err(error)) = ended {
                log::warn!("soloist: could not sign in: {error:#}");
            }
        }
        match signed_in {
            None => SignIn::NotRunning,
            Some(true) => {
                self.signing_in.abort_all();
                SignIn::Done
            }
            Some(false) if self.signing_in.is_empty() => SignIn::NeedsSpotifyApp,
            Some(false) => SignIn::InProgress,
        }
    }

    /// Ends the program and waits until it has let go of its data folder.
    async fn close(self) {
        if let Some(mut program) = self.program {
            let _ = tokio::time::timeout(EXIT_TIMEOUT, program.child.kill()).await;
        }
    }
}

async fn connect(port: u16) -> Result<WebSocketStream<TcpStream>> {
    let stream = TcpStream::connect(("127.0.0.1", port)).await?;
    let request = format!("ws://127.0.0.1:{port}");
    let (socket, _) = tokio_tungstenite::client_async(request, stream).await?;
    Ok(socket)
}

/// Never resolves when there is no program to watch.
async fn exited(program: &mut Option<Program>) -> std::io::Result<ExitStatus> {
    match program {
        Some(program) => program.child.wait().await,
        None => std::future::pending().await,
    }
}

fn exit_reason(status: ExitStatus, at_start: bool) -> &'static str {
    log::warn!("soloist: the program ended with {status}");
    match status.code() {
        Some(EXPIRED) => "This version of Soloist has expired. Update it in Settings",
        _ if at_start => {
            "Soloist did not start. Restart Windence or set Soloist up again in Settings"
        }
        _ => "Soloist stopped",
    }
}

/// Soloist without a window or output, ended when its handle is dropped.
fn command(program: &Path) -> tokio::process::Command {
    let mut command = tokio::process::Command::new(program);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(target_os = "windows")]
    command.creation_flags(::windows::Win32::System::Threading::CREATE_NO_WINDOW.0);
    command
}

impl Program {
    fn start(installation: &Installation, port: u16, said: UnboundedSender<Said>) -> Result<Self> {
        let path = installation.program();
        let mut child = command(&path)
            .args([
                "--device-name",
                DEVICE_NAME,
                "--integrator-name",
                "windence",
            ])
            .args(["--ws", &format!("127.0.0.1:{port}")])
            .arg("--data-dir")
            .arg(installation.data())
            .arg("--cache-dir")
            .arg(installation.cache())
            // Says where the sign-in is taken.
            .arg("--verbose")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("could not start Soloist from {}", path.display()))?;
        if let Some(output) = child.stdout.take() {
            tokio::spawn(sign_in::listen(output, said.clone()));
        }
        if let Some(output) = child.stderr.take() {
            tokio::spawn(sign_in::listen(output, said));
        }
        Ok(Self {
            #[cfg(target_os = "windows")]
            _job: job::Job::holding(&child)?,
            child,
        })
    }
}

/// Ends Soloist with Windence, even when Windence crashes. One left behind
/// would keep its data folder locked and stop the next one from starting.
#[cfg(target_os = "windows")]
mod job {
    use std::os::windows::io::{FromRawHandle as _, OwnedHandle};

    use anyhow::{Context as _, Result};
    use windows::Win32::{
        Foundation::HANDLE,
        System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject,
        },
    };

    pub(super) struct Job(#[expect(dead_code, reason = "held to keep the job open")] OwnedHandle);

    impl Job {
        pub(super) fn holding(child: &tokio::process::Child) -> Result<Self> {
            let process = child.raw_handle().context("Soloist has already stopped")?;
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            // SAFETY: the job handle is fresh and owned from here on, `limits`
            // is the structure this information class asks for, and `child`
            // keeps its process handle open during the call.
            unsafe {
                let job = CreateJobObjectW(None, None)?;
                let owned = OwnedHandle::from_raw_handle(job.0);
                SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    (&raw const limits).cast(),
                    size_of_val(&limits) as u32,
                )?;
                AssignProcessToJobObject(job, HANDLE(process))?;
                Ok(Self(owned))
            }
        }
    }
}

async fn run(source: Source, mut orders: UnboundedReceiver<Order>, sign_in: watch::Sender<SignIn>) {
    let mut deck = Deck::default();
    let mut reports: Vec<UnboundedSender<EngineEvent>> = Vec::new();
    let mut link: Option<Link> = None;
    let mut opening = Some(tokio::spawn(Link::open(source.clone())));
    let mut ticks = tokio::time::interval(TICK);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            order = orders.recv() => match order {
                Some(Order::Quit) | None => break,
                Some(order) => obey(order, &mut deck, &mut reports),
            },
            opened = finished(&mut opening) => {
                opening = None;
                match opened {
                    Ok(opened) => {
                        log::info!("soloist: connected");
                        link = Some(opened);
                    }
                    Err(error) => {
                        log::warn!("soloist: could not start: {error:#}");
                        deck.closed(&error.to_string(), Instant::now());
                    }
                }
            }
            message = receive(&mut link) => match message {
                Some(message) => deck.receive(message, Instant::now()),
                None => {
                    if let Some(mut link) = link.take() {
                        let reason = link.why_lost().await;
                        link.close().await;
                        deck.closed(reason, Instant::now());
                    }
                }
            },
            _ = ticks.tick() => deck.tick(Instant::now()),
        }
        let now = link
            .as_mut()
            .map_or(SignIn::NotRunning, |link| link.sign_in(deck.signed_in()));
        sign_in.send_if_modified(|known| std::mem::replace(known, now) != now);
        for step in deck.take_steps() {
            match step {
                Step::Reopen => {
                    log::info!("soloist: starting afresh");
                    if let Some(link) = link.take() {
                        link.close().await;
                    }
                    if opening.is_none() {
                        opening = Some(tokio::spawn(Link::open(source.clone())));
                    }
                }
                Step::Open if link.is_none() && opening.is_none() => {
                    opening = Some(tokio::spawn(Link::open(source.clone())));
                }
                Step::Open => {}
                Step::Send(command) => {
                    if let Some(link) = &mut link
                        && let Err(error) = link.socket.send(Frame::text(command.to_json())).await
                    {
                        // The next read fails too, and that is where the
                        // lost connection is dealt with.
                        log::warn!("soloist: could not send a command: {error}");
                    }
                }
                Step::Report(event) => {
                    reports.retain(|report| report.send(event.clone()).is_ok());
                }
            }
        }
    }
    if let Some(opening) = opening {
        opening.abort();
        let _ = opening.await;
    }
    // `quit` waits for `orders` to go, which outlives the program this way.
    if let Some(link) = link {
        link.close().await;
    }
}

fn obey(order: Order, deck: &mut Deck, reports: &mut Vec<UnboundedSender<EngineEvent>>) {
    let now = Instant::now();
    match order {
        Order::Load {
            uri,
            playing,
            position_ms,
        } => deck.load(uri, playing, position_ms, now),
        Order::Play => deck.play(now),
        Order::Pause => deck.pause(),
        Order::Seek(position_ms) => deck.seek(position_ms, now),
        Order::SetVolume(volume) => deck.set_volume(volume),
        Order::Stop => deck.stop(now),
        Order::Quit => {}
        Order::GiveUp => deck.give_up(now),
        Order::Report(report) => {
            // A track that is not playing sends nothing by itself, so a new
            // listener is told where it stands.
            let current = deck.position(now);
            if current.is_none_or(|event| report.send(event).is_ok()) {
                reports.push(report);
            }
        }
    }
}

async fn finished(opening: &mut Option<JoinHandle<Result<Link>>>) -> Result<Link> {
    match opening {
        Some(opening) => opening.await.context("starting Soloist was cut short")?,
        None => std::future::pending().await,
    }
}

async fn receive(link: &mut Option<Link>) -> Option<Message> {
    match link {
        Some(link) => link.receive().await,
        None => std::future::pending().await,
    }
}
