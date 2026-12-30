#![deny(unsafe_code)]
#![warn(clippy::redundant_closure)]
#![warn(clippy::implicit_clone)]
#![warn(clippy::uninlined_format_args)]
#![warn(missing_docs)]

//! Snapcast server library — embeddable synchronized multiroom audio server.
//!
//! See also: [`snapcast-client`](https://docs.rs/snapcast-client) for the client library.
//! # Architecture
//!
//! The server is built around a channel-based API matching `snapcast-client`:
//!
//! - [`SnapServer`] is the main entry point
//! - [`ServerEvent`] flows from server → consumer (client connected, stream status, custom messages)
//! - [`ServerCommand`] flows from consumer → server (typed mutations, custom messages, stop)
//!
//! # Example
//!
//! ```no_run
//! use snapcast_server::{SnapServer, ServerConfig, ServerEvent, ServerCommand};
//!
//! # async fn example() -> anyhow::Result<()> {
//! let config = ServerConfig::default();
//! let (mut server, mut events) = SnapServer::new(config);
//! let _audio_tx = server.add_stream("default");
//! let cmd = server.command_sender();
//!
//! tokio::spawn(async move {
//!     while let Some(event) = events.recv().await {
//!         match event {
//!             ServerEvent::ClientConnected { id, ref hello } => {
//!                 tracing::info!(id, name = hello.host_name, "Client connected");
//!             }
//!             _ => {}
//!         }
//!     }
//! });
//!
//! // The library opens no ports: the embedder binds and hands in the listener.
//! let listener = tokio::net::TcpListener::bind("0.0.0.0:1704").await?;
//! server.serve(listener).await?;
//! # Ok(())
//! # }
//! ```
//!
//! # Logging
//!
//! The server logs with [`tracing`]. Its own tasks and the per-stream encoder
//! threads run in the tracing context of the caller of [`SnapServer::serve`],
//! so a scoped subscriber or an enclosing span set by the embedder (for
//! example to tag the events of one of several servers) applies to them too.

use std::sync::Arc;

use tokio::sync::{broadcast, mpsc};
use tracing::Instrument;

// Re-export proto types that embedders need
#[cfg(feature = "custom-protocol")]
pub use snapcast_proto::CustomMessage;
#[cfg(feature = "encryption")]
pub use snapcast_proto::DEFAULT_ENCRYPTION_PSK;
pub use snapcast_proto::SampleFormat;
pub use snapcast_proto::message::hello::Hello;
pub use snapcast_proto::{DEFAULT_SAMPLE_FORMAT, DEFAULT_STREAM_PORT};

const EVENT_CHANNEL_SIZE: usize = 256;
const COMMAND_CHANNEL_SIZE: usize = 64;
pub(crate) const AUDIO_CHANNEL_SIZE: usize = 256;

/// Channel size for F32 embedded sources — backpressure from encoder pacing.
const F32_CHANNEL_SIZE: usize = 1;

/// Audio data pushed by the consumer — either f32 or raw PCM.
#[derive(Debug, Clone)]
pub enum AudioData {
    /// Interleaved f32 samples (from DSP, EQ, AirPlay receivers).
    /// Range: -1.0 to 1.0.
    F32(Vec<f32>),
    /// Raw interleaved PCM bytes at the stream's configured sample format
    /// (from pipe/file/process readers). Byte order: little-endian.
    Pcm(Vec<u8>),
}

/// A timestamped audio frame for server input.
#[derive(Debug, Clone)]
pub struct AudioFrame {
    /// Audio samples.
    pub data: AudioData,
    /// Timestamp in microseconds (server time).
    pub timestamp_usec: i64,
}

/// Buffered sender for F32 audio that handles chunking, timestamping, and gap detection.
///
/// Accumulates variable-size F32 sample buffers and emits fixed-size 20ms chunks
/// with monotonic timestamps. Automatically resets on playback gaps (>500ms).
///
/// Created by [`SnapServer::add_f32_stream`].
pub struct F32AudioSender {
    tx: mpsc::Sender<AudioFrame>,
    buf: Vec<f32>,
    chunk_samples: usize,
    channels: u16,
    sample_rate: u32,
    ts: Option<time::ChunkTimestamper>,
    last_send: std::time::Instant,
}

impl F32AudioSender {
    fn new(tx: mpsc::Sender<AudioFrame>, sample_rate: u32, channels: u16) -> Self {
        let chunk_samples = (sample_rate as usize * 20 / 1000) * channels as usize;
        Self {
            tx,
            buf: Vec::with_capacity(chunk_samples * 2),
            chunk_samples,
            channels,
            sample_rate,
            ts: None,
            last_send: std::time::Instant::now(),
        }
    }

    /// Push interleaved F32 samples. Variable-size input is accumulated and
    /// emitted as fixed 20ms chunks. Returns when all complete chunks are sent.
    pub async fn send(
        &mut self,
        samples: &[f32],
    ) -> Result<(), mpsc::error::SendError<AudioFrame>> {
        let now = std::time::Instant::now();
        if now.duration_since(self.last_send) > std::time::Duration::from_millis(500) {
            self.ts = None;
            self.buf.clear();
        }
        self.last_send = now;

        self.buf.extend_from_slice(samples);
        let ch = self.channels.max(1) as usize;
        while self.buf.len() >= self.chunk_samples {
            let chunk: Vec<f32> = self.buf.drain(..self.chunk_samples).collect();
            let frames = (self.chunk_samples / ch) as u32;
            let ts = self
                .ts
                .get_or_insert_with(|| time::ChunkTimestamper::new(self.sample_rate));
            let timestamp_usec = ts.next(frames);
            self.tx
                .send(AudioFrame {
                    data: AudioData::F32(chunk),
                    timestamp_usec,
                })
                .await?;
        }
        Ok(())
    }

    /// Flush remaining samples (< 20ms) as a final short chunk.
    /// Call at end-of-track to avoid losing the last few milliseconds.
    pub async fn flush(&mut self) -> Result<(), mpsc::error::SendError<AudioFrame>> {
        if self.buf.is_empty() {
            return Ok(());
        }
        let chunk: Vec<f32> = std::mem::take(&mut self.buf);
        let ch = self.channels.max(1) as usize;
        let frames = (chunk.len() / ch) as u32;
        let ts = self
            .ts
            .get_or_insert_with(|| time::ChunkTimestamper::new(self.sample_rate));
        let timestamp_usec = ts.next(frames);
        self.tx
            .send(AudioFrame {
                data: AudioData::F32(chunk),
                timestamp_usec,
            })
            .await
    }
}

/// An encoded audio chunk ready to be sent to clients.
#[derive(Debug, Clone)]
pub struct WireChunkData {
    /// Stream ID this chunk belongs to.
    pub stream_id: String,
    /// Server timestamp in microseconds.
    pub timestamp_usec: i64,
    /// Encoded audio data.
    pub data: Vec<u8>,
}

pub mod auth;
pub(crate) mod command;
#[cfg(feature = "encryption")]
pub(crate) mod crypto;
pub(crate) mod encoder;
pub(crate) mod session;
pub mod state;
pub use state::ServerState;
pub mod status;
pub(crate) mod stream_status;
pub(crate) mod streams;
pub mod time;

/// Settings update pushed to a streaming client via binary protocol.
#[derive(Debug, Clone)]
pub struct ClientSettingsUpdate {
    /// Target client ID.
    pub client_id: String,
    /// Buffer size in ms.
    pub buffer_ms: i32,
    /// Latency offset in ms.
    pub latency: i32,
    /// Volume (0–100).
    pub volume: u16,
    /// Mute state.
    pub muted: bool,
}

/// Events emitted by the server to the consumer.
#[derive(Debug)]
#[non_exhaustive]
pub enum ServerEvent {
    /// Server state changed and should be persisted by the embedder.
    ///
    /// Emitted after every command that changes the state, and after a client
    /// connects (it may be new, with a new group) or disconnects, following its
    /// [`ServerEvent::ClientConnected`] / [`ServerEvent::ClientDisconnected`].
    /// Carries a snapshot taken right after the mutation. The library performs
    /// no persistence itself; an embedder that wants durability should debounce
    /// these and write the latest snapshot off the event loop.
    StateChanged(state::ServerState),
    /// A client connected via the binary protocol.
    ClientConnected {
        /// Unique client identifier.
        id: String,
        /// The client's Hello message with all connection metadata.
        hello: snapcast_proto::message::hello::Hello,
    },
    /// A client disconnected.
    ClientDisconnected {
        /// Unique client identifier.
        id: String,
    },
    /// A client's volume changed.
    ClientVolumeChanged {
        /// Client ID.
        client_id: String,
        /// New volume (0–100).
        volume: u16,
        /// Mute state.
        muted: bool,
    },
    /// A client's latency changed.
    ClientLatencyChanged {
        /// Client ID.
        client_id: String,
        /// New latency in ms.
        latency: i32,
    },
    /// A client's name changed.
    ClientNameChanged {
        /// Client ID.
        client_id: String,
        /// New name.
        name: String,
    },
    /// A group's stream assignment changed.
    GroupStreamChanged {
        /// Group ID.
        group_id: String,
        /// New stream ID.
        stream_id: String,
    },
    /// A group's mute state changed.
    GroupMuteChanged {
        /// Group ID.
        group_id: String,
        /// Mute state.
        muted: bool,
    },
    /// A stream's status changed (playing, idle, unknown).
    StreamStatus {
        /// Stream identifier.
        stream_id: String,
        /// New status.
        status: String,
    },
    /// Stream metadata/properties changed.
    StreamMetaChanged {
        /// Stream identifier.
        stream_id: String,
        /// Updated properties.
        metadata: std::collections::HashMap<String, serde_json::Value>,
    },
    /// A group's name changed.
    GroupNameChanged {
        /// Group ID.
        group_id: String,
        /// New name.
        name: String,
    },
    /// Server state changed — groups were reorganized (created, deleted, merged).
    ///
    /// Emitted after structural changes like `SetGroupClients` or `DeleteClient`
    /// when the group topology changes. Mirrors `Server.OnUpdate` in the C++ snapserver.
    /// The consumer should re-read server status via `GetStatus`.
    ServerUpdated,
    /// A stream control command was received (play, pause, next, seek, etc.).
    ///
    /// The library forwards this to the embedder since it doesn't own stream readers.
    StreamControl {
        /// Stream ID.
        stream_id: String,
        /// Command name.
        command: String,
        /// Optional parameters.
        params: serde_json::Value,
    },
    /// A controller set a player property of a stream (JSON-RPC
    /// `Stream.SetProperty`: `loopStatus`, `shuffle`, `volume`, `mute`, `rate`).
    ///
    /// Forwarded to the embedder, which owns the stream's player (as the C++
    /// server forwards it to the stream's control script). The embedder applies
    /// it and reports the new state with the stream's properties.
    StreamSetProperty {
        /// Stream ID.
        stream_id: String,
        /// Property name.
        property: String,
        /// New value (validated for the known properties).
        value: serde_json::Value,
    },
    /// Custom binary protocol message from a streaming client.
    #[cfg(feature = "custom-protocol")]
    CustomMessage {
        /// Client ID.
        client_id: String,
        /// The custom message.
        message: snapcast_proto::CustomMessage,
    },
}

/// Commands the consumer sends to the server.
#[derive(Debug)]
#[non_exhaustive]
pub enum ServerCommand {
    /// Set a client's volume.
    SetClientVolume {
        /// Client ID.
        client_id: String,
        /// Volume (0–100).
        volume: u16,
        /// Mute state.
        muted: bool,
    },
    /// Set a client's latency offset.
    SetClientLatency {
        /// Client ID.
        client_id: String,
        /// Latency in milliseconds.
        latency: i32,
    },
    /// Set a client's display name.
    SetClientName {
        /// Client ID.
        client_id: String,
        /// New name.
        name: String,
    },
    /// Assign a stream to a group.
    SetGroupStream {
        /// Group ID.
        group_id: String,
        /// Stream ID.
        stream_id: String,
    },
    /// Mute/unmute a group.
    SetGroupMute {
        /// Group ID.
        group_id: String,
        /// Mute state.
        muted: bool,
    },
    /// Set a group's display name.
    SetGroupName {
        /// Group ID.
        group_id: String,
        /// New name.
        name: String,
    },
    /// Move clients to a group.
    SetGroupClients {
        /// Group ID.
        group_id: String,
        /// Client IDs.
        clients: Vec<String>,
    },
    /// Delete a client from the server.
    DeleteClient {
        /// Client ID.
        client_id: String,
    },
    /// Set stream metadata (artist, title, album, etc.).
    SetStreamMeta {
        /// Stream ID.
        stream_id: String,
        /// Metadata key-value pairs.
        metadata: std::collections::HashMap<String, serde_json::Value>,
    },
    /// Request dynamic stream addition from an application shell.
    ///
    /// The embeddable library does not own stream readers, so it answers this
    /// URI-based request (JSON-RPC `Stream.AddStream`) with an error. Binaries or
    /// embedders create streams before [`SnapServer::serve`], or at runtime with
    /// [`ServerCommand::AddAudioStream`] for audio they feed themselves.
    AddStream {
        /// Stream source URI (e.g. `pipe:///tmp/snapfifo?name=default`).
        uri: String,
        /// Response: the stream ID assigned.
        response_tx: tokio::sync::oneshot::Sender<Result<String, String>>,
    },
    /// Add an audio stream fed by the embedder while the server runs: the
    /// runtime counterpart of [`SnapServer::add_stream_with_config`].
    ///
    /// The server creates the stream's encoder, lists the stream in its state,
    /// registers its codec with the sessions and answers with the sender for its
    /// audio frames, then emits [`ServerEvent::StateChanged`] and
    /// [`ServerEvent::ServerUpdated`]. No client is moved to the new stream;
    /// assign groups with [`ServerCommand::SetGroupStream`].
    ///
    /// Errors (as text): the name is empty, a stream of that name is running,
    /// or the codec or sample format in `config` is invalid.
    ///
    /// ```no_run
    /// # async fn example(commands: tokio::sync::mpsc::Sender<snapcast_server::ServerCommand>) -> Result<(), Box<dyn std::error::Error>> {
    /// use snapcast_server::{ServerCommand, StreamConfig};
    ///
    /// let (response_tx, response_rx) = tokio::sync::oneshot::channel();
    /// commands
    ///     .send(ServerCommand::AddAudioStream {
    ///         name: "Zone2".into(),
    ///         config: StreamConfig::default(),
    ///         response_tx,
    ///     })
    ///     .await?;
    /// let audio_tx = response_rx.await??;
    /// # let _ = audio_tx;
    /// # Ok(())
    /// # }
    /// ```
    AddAudioStream {
        /// Stream name (its id in the state and the JSON-RPC API).
        name: String,
        /// Codec and sample format; unset fields inherit from [`ServerConfig`].
        config: StreamConfig,
        /// Response: the sender for the stream's audio frames.
        response_tx: tokio::sync::oneshot::Sender<Result<mpsc::Sender<AudioFrame>, String>>,
    },
    /// Remove a stream: it leaves the state, groups playing it are left without
    /// a stream, and its encoder stops, so its audio sender reports the channel
    /// as closed. The name can be added again afterwards.
    RemoveStream {
        /// Stream ID to remove.
        stream_id: String,
    },
    /// Forward a control command to a stream (play, pause, next, etc.).
    StreamControl {
        /// Stream ID.
        stream_id: String,
        /// Command name (e.g. "next", "previous", "pause", "seek").
        command: String,
        /// Optional command parameter (e.g. seek position).
        params: serde_json::Value,
    },
    /// Forward a player property to a stream's owner (`loopStatus`, `shuffle`,
    /// `volume`, `mute`, `rate`); see [`ServerEvent::StreamSetProperty`].
    StreamSetProperty {
        /// Stream ID.
        stream_id: String,
        /// Property name.
        property: String,
        /// New value.
        value: serde_json::Value,
    },
    /// Get full server status.
    GetStatus {
        /// Response channel.
        response_tx: tokio::sync::oneshot::Sender<status::ServerStatus>,
    },
    /// Send a custom binary protocol message to a streaming client.
    #[cfg(feature = "custom-protocol")]
    SendToClient {
        /// Target client ID.
        client_id: String,
        /// The custom message.
        message: snapcast_proto::CustomMessage,
    },
    /// Stop the server gracefully.
    Stop,
}

/// Default codec based on compiled features.
fn default_codec() -> &'static str {
    #[cfg(feature = "flac")]
    return snapcast_proto::CODEC_FLAC;
    #[cfg(all(feature = "f32lz4", not(feature = "flac")))]
    return snapcast_proto::CODEC_F32LZ4;
    #[cfg(not(any(feature = "flac", feature = "f32lz4")))]
    return snapcast_proto::CODEC_PCM;
}

/// Server configuration for the embeddable library.
pub struct ServerConfig {
    /// Audio buffer size in milliseconds. Default: 1000.
    pub buffer_ms: u32,
    /// Codec name, e.g. "flac", "f32lz4", "pcm".
    /// Default: "flac" (feature-dependent: flac > f32lz4 > pcm).
    pub codec: String,
    /// Default sample format. Default: 48000:16:2.
    pub sample_format: String,

    /// Auth validator for streaming clients. `None` = no auth required.
    pub auth: Option<std::sync::Arc<dyn auth::AuthValidator>>,
    /// Client filter — called after Hello to accept/reject connections.
    /// `None` = accept all clients.
    pub client_filter: Option<std::sync::Arc<dyn auth::ClientFilter>>,
    /// Pre-shared key for f32lz4 encryption. `None` = no encryption.
    #[cfg(feature = "encryption")]
    pub encryption_psk: Option<String>,
    /// Initial server state to seed on startup (clients, groups). `None` = empty.
    ///
    /// The library performs no file I/O: the embedder loads this snapshot (e.g.
    /// from disk) before [`SnapServer::new`] and persists subsequent
    /// [`ServerEvent::StateChanged`] events itself.
    pub initial_state: Option<state::ServerState>,
    /// Send audio data to muted clients. Default: false (skip muted, saves bandwidth).
    pub send_audio_to_muted: bool,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            buffer_ms: snapcast_proto::DEFAULT_BUFFER_MS,
            codec: default_codec().into(),
            sample_format: snapcast_proto::DEFAULT_SAMPLE_FORMAT_STRING.into(),

            auth: None,
            client_filter: None,
            #[cfg(feature = "encryption")]
            encryption_psk: None,
            initial_state: None,
            send_audio_to_muted: false,
        }
    }
}

/// Per-stream configuration. If `None`, inherits from [`ServerConfig`].
#[derive(Debug, Clone, Default)]
pub struct StreamConfig {
    /// Codec override (e.g. "flac", "f32lz4", "opus", "ogg", "pcm").
    pub codec: Option<String>,
    /// Sample format override (e.g. "48000:16:2").
    pub sample_format: Option<String>,
}

/// The embeddable Snapcast server.
pub struct SnapServer {
    config: ServerConfig,
    event_tx: mpsc::Sender<ServerEvent>,
    command_tx: mpsc::Sender<ServerCommand>,
    command_rx: Option<mpsc::Receiver<ServerCommand>>,
    /// Named audio streams — each gets its own encoder at run().
    streams: Vec<(String, StreamConfig, mpsc::Receiver<AudioFrame>)>,
    /// Broadcast channel for encoded chunks → sessions.
    chunk_tx: broadcast::Sender<WireChunkData>,
}

/// Spawn a per-stream encode loop on a dedicated thread.
///
/// Receives `AudioFrame`, passes `AudioData` directly to the encoder,
/// and broadcasts encoded `WireChunkData` to sessions.
///
/// The thread runs in the caller's tracing context (dispatcher and current
/// span). A new thread starts without one, so an embedder's scoped subscriber
/// or span would otherwise miss the encoder's events.
#[allow(clippy::too_many_arguments)]
fn spawn_stream_encoder(
    stream_id: String,
    rx: mpsc::Receiver<AudioFrame>,
    stop: tokio::sync::oneshot::Receiver<()>,
    enc: Box<dyn encoder::Encoder>,
    chunk_tx: broadcast::Sender<WireChunkData>,
    format: SampleFormat,
    status: stream_status::StatusReporter,
) {
    let dispatch = tracing::dispatcher::get_default(Clone::clone);
    let span = tracing::Span::current();
    std::thread::spawn(move || {
        tracing::dispatcher::with_default(&dispatch, || {
            span.in_scope(|| {
                run_stream_encoder(stream_id, rx, stop, enc, chunk_tx, format, status);
            });
        });
    });
}

/// The encode loop of [`spawn_stream_encoder`], on its own current-thread runtime.
///
/// Ends when all senders of `rx` are dropped, or when `stop` fires or is
/// dropped (the stream was removed, or the server stopped). It also tracks the
/// stream's status ([`stream_status`]): `playing` while audio that isn't silent
/// comes, `idle` after the threshold of silence or of no audio.
fn run_stream_encoder(
    stream_id: String,
    mut rx: mpsc::Receiver<AudioFrame>,
    mut stop: tokio::sync::oneshot::Receiver<()>,
    mut enc: Box<dyn encoder::Encoder>,
    chunk_tx: broadcast::Sender<WireChunkData>,
    format: SampleFormat,
    status: stream_status::StatusReporter,
) {
    let (sample_rate, channels) = (format.rate(), format.channels());
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .expect("encoder runtime");

    tracing::debug!(stream = %stream_id, codec = enc.name(), "Stream encoder started");
    rt.block_on(async {
        let mut next_tick: Option<tokio::time::Instant> = None;
        let mut tracker = stream_status::StatusTracker::new();
        loop {
            // Without audio, the stream turns idle once its last audio has
            // played out (server time) plus the threshold.
            let idle_in = tracker
                .deadline_usec()
                .map(|at| std::time::Duration::from_micros((at - time::now_usec()).max(0) as u64));
            let frame = tokio::select! {
                frame = rx.recv() => match frame {
                    Some(frame) => frame,
                    None => break,
                },
                _ = &mut stop => break,
                () = tokio::time::sleep(idle_in.unwrap_or_default()), if idle_in.is_some() => {
                    if let Some(changed) = tracker.on_deadline() {
                        status.report(changed).await;
                    }
                    continue;
                }
            };
            let changed = tracker.on_frame(
                stream_status::is_silent(&frame.data),
                frame.timestamp_usec,
                stream_status::duration_usec(
                    &frame.data,
                    sample_rate,
                    channels,
                    format.frame_size(),
                ),
            );
            if let Some(changed) = changed {
                status.report(changed).await;
            }
            // Pace F32 sources to realtime (pipe sources pace naturally via blocking read)
            if let AudioData::F32(ref samples) = frame.data {
                let num_frames = samples.len() / channels.max(1) as usize;
                let chunk_dur = std::time::Duration::from_micros(
                    (num_frames as u64 * 1_000_000) / sample_rate as u64,
                );
                let now = tokio::time::Instant::now();
                let tick = next_tick.get_or_insert(now);
                // Reset on gap (>500ms behind wall clock)
                if now.checked_duration_since(*tick + chunk_dur)
                    > Some(std::time::Duration::from_millis(500))
                {
                    *tick = now;
                }
                *tick += chunk_dur;
                tokio::time::sleep_until(*tick).await;
            }
            // Block encoders (FLAC) emit older, buffered samples first: stamp the
            // chunk with the time of its first sample, not of the newest input.
            let pending = enc.pending_frames();
            match enc.encode(&frame.data) {
                Ok(encoded) if !encoded.data.is_empty() => {
                    let _ = chunk_tx.send(WireChunkData {
                        stream_id: stream_id.clone(),
                        timestamp_usec: encoder::first_sample_timestamp_usec(
                            frame.timestamp_usec,
                            pending,
                            sample_rate,
                        ),
                        data: encoded.data,
                    });
                }
                Err(e) => {
                    tracing::warn!(stream = %stream_id, error = %e, "Encode failed");
                }
                _ => {} // encoder buffering
            }
        }
        // The sender is gone (or the stream removed): no more audio.
        if let Some(changed) = tracker.on_deadline() {
            status.report(changed).await;
        }
    });
    tracing::debug!(stream = %stream_id, "Stream encoder stopped");
}

/// Convert f32 samples to PCM bytes at the given bit depth.
impl SnapServer {
    /// Create a new server. Returns the server and event receiver.
    pub fn new(config: ServerConfig) -> (Self, mpsc::Receiver<ServerEvent>) {
        let (event_tx, event_rx) = mpsc::channel(EVENT_CHANNEL_SIZE);
        let (command_tx, command_rx) = mpsc::channel(COMMAND_CHANNEL_SIZE);
        let (chunk_tx, _) = broadcast::channel(256);
        let server = Self {
            config,
            event_tx,
            command_tx,
            command_rx: Some(command_rx),
            streams: Vec::new(),
            chunk_tx,
        };
        (server, event_rx)
    }

    /// Add a named audio stream. Returns a sender for pushing audio frames.
    ///
    /// Uses the server's default codec and sample format.
    pub fn add_stream(&mut self, name: &str) -> mpsc::Sender<AudioFrame> {
        self.add_stream_with_config(name, StreamConfig::default())
    }

    /// Add a named F32 audio stream with automatic chunking and timestamping.
    ///
    /// Returns an [`F32AudioSender`] that accepts variable-size F32 sample buffers
    /// and handles 20ms chunking, monotonic timestamps, and gap detection internally.
    ///
    /// # Errors
    /// Returns an error if the server's `sample_format` cannot be parsed.
    pub fn add_f32_stream(&mut self, name: &str) -> Result<F32AudioSender, String> {
        let sf: SampleFormat =
            self.config.sample_format.parse().map_err(|e| {
                format!("invalid sample_format '{}': {e}", self.config.sample_format)
            })?;
        let (tx, rx) = mpsc::channel(F32_CHANNEL_SIZE);
        self.streams
            .push((name.to_string(), StreamConfig::default(), rx));
        Ok(F32AudioSender::new(tx, sf.rate(), sf.channels()))
    }

    /// Add a named audio stream with per-stream codec/format overrides.
    pub fn add_stream_with_config(
        &mut self,
        name: &str,
        config: StreamConfig,
    ) -> mpsc::Sender<AudioFrame> {
        let (tx, rx) = mpsc::channel(AUDIO_CHANNEL_SIZE);
        self.streams.push((name.to_string(), config, rx));
        tx
    }

    /// Get a cloneable command sender.
    pub fn command_sender(&self) -> mpsc::Sender<ServerCommand> {
        self.command_tx.clone()
    }

    /// Access the server configuration.
    pub fn config(&self) -> &ServerConfig {
        &self.config
    }

    /// Run the server. Blocks until stopped or a fatal error occurs.
    pub async fn serve(&mut self, listener: tokio::net::TcpListener) -> anyhow::Result<()> {
        let mut command_rx = self
            .command_rx
            .take()
            .ok_or_else(|| anyhow::anyhow!("serve() already called"))?;

        let event_tx = self.event_tx.clone();

        let sample_format: snapcast_proto::SampleFormat = self
            .config
            .sample_format
            .parse()
            .unwrap_or(snapcast_proto::DEFAULT_SAMPLE_FORMAT);

        anyhow::ensure!(
            !self.streams.is_empty(),
            "No streams configured — call add_stream() before run()"
        );

        tracing::info!(
            local_addr = ?listener.local_addr().ok(),
            "Snapserver starting"
        );

        // Encoders and encode threads, now and for streams added at runtime.
        let starter = streams::StreamStarter::new(
            self.config.codec.clone(),
            sample_format,
            #[cfg(feature = "encryption")]
            self.config.encryption_psk.clone(),
            self.chunk_tx.clone(),
            self.event_tx.clone(),
        );
        // Create default encoder first, so an invalid codec fails before anything runs.
        let mut default_enc = Some(starter.create_encoder(&StreamConfig::default())?);
        let streams = std::mem::take(&mut self.streams);

        // Shared state for command handlers — seeded from the embedder-supplied
        // snapshot (the library reads no files).
        let initial_state = self.config.initial_state.take().unwrap_or_default();
        let shared_state = Arc::new(tokio::sync::Mutex::new(initial_state));

        // Create session server before stream registration
        // (SessionServer only needs the first stream's name, for default routing)
        let first_name = streams
            .first()
            .map(|(n, _, _)| n.clone())
            .unwrap_or_default();
        let session_srv = Arc::new(session::SessionServer::new(session::SessionServerConfig {
            buffer_ms: self.config.buffer_ms as i32,
            auth: self.config.auth.clone(),
            client_filter: self.config.client_filter.clone(),
            shared_state: Arc::clone(&shared_state),
            default_stream: first_name.clone(),
            send_audio_to_muted: self.config.send_audio_to_muted,
        }));

        // Spawn per-stream encode loops — reuse default_enc for the first default stream
        for (name, mut stream_cfg, rx) in streams {
            // Streams added before serve() fall back to the default format when
            // theirs does not parse (runtime additions get an error instead).
            if let Some(format) = &stream_cfg.sample_format
                && format.parse::<snapcast_proto::SampleFormat>().is_err()
            {
                tracing::warn!(stream = %name, format, "Invalid sample format, using the default");
                stream_cfg.sample_format = None;
            }
            let (enc, format) = match default_enc.take() {
                Some(default)
                    if stream_cfg.codec.is_none() && stream_cfg.sample_format.is_none() =>
                {
                    default
                }
                other => {
                    default_enc = other;
                    starter.create_encoder(&stream_cfg)?
                }
            };
            starter
                .start(&name, enc, format, rx, &shared_state, &session_srv)
                .await;
        }

        let session_for_run = Arc::clone(&session_srv);
        let session_event_tx = event_tx.clone();
        let session_chunk_tx = self.chunk_tx.clone();
        let session_handle = tokio::spawn(
            async move {
                if let Err(e) = session_for_run
                    .run(listener, session_chunk_tx, session_event_tx)
                    .await
                {
                    tracing::error!(error = %e, "Session server error");
                }
            }
            .in_current_span(),
        );

        let dispatcher = command::Dispatcher {
            shared_state: Arc::clone(&shared_state),
            session_srv: Arc::clone(&session_srv),
            event_tx: event_tx.clone(),
            buffer_ms: self.config.buffer_ms as i32,
            streams: starter,
        };

        // Main loop
        loop {
            tokio::select! {
                cmd = command_rx.recv() => {
                    match cmd {
                        Some(ServerCommand::Stop) | None => {
                            tracing::info!("Server stopped");
                            session_handle.abort();
                            return Ok(());
                        }
                        Some(cmd) => dispatcher.dispatch(cmd).await,
                    }
                }
            }
        }
    }
}
