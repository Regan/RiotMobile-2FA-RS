use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use prost::Message;
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, RootCertStore};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::watch;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;

use crate::core::auth_totp::record_server_unix_ms;
use crate::core::models::{FcmCredentials, MfaPushPayload};
use crate::net::fcm::ece_aesgcm::decrypt_aesgcm;
use crate::net::fcm::proto::{
    AUTH_SERVICE_ANDROID_ID, Close, DataMessageStanza, Extension, HeartbeatAck, HeartbeatPing,
    HeartbeatStat, IQ_TYPE_SET, IqStanza, LoginRequest, LoginResponse, MCS_SELECTIVE_ACK_ID,
    MCS_VERSION, SelectiveAck, Setting, StreamErrorStanza, TAG_CLOSE, TAG_DATA_MESSAGE_STANZA,
    TAG_HEARTBEAT_ACK, TAG_HEARTBEAT_PING, TAG_IQ_STANZA, TAG_LOGIN_REQUEST, TAG_LOGIN_RESPONSE,
    TAG_STREAM_ERROR_STANZA,
};
use crate::net::fcm::register::CHROME_VERSION;

const MCS_HOST: &str = "mtalk.google.com";
const MCS_PORT: u16 = 5228;
const CLIENT_HEARTBEAT_SECS: u64 = 20;
const HEARTBEAT_TIMEOUT_SECS: u64 = 10;

pub enum McsOutput {
    Connected,
    Push {
        payload: Box<MfaPushPayload>,
        persistent_id: Option<String>,
    },
    /// A push arrived that could not be decrypted/parsed; caller still persists its ID
    /// so it will not be replayed on future reconnects.
    SkippedPersistentId(String),
}

#[allow(deprecated)]
fn build_tls_connector() -> TlsConnector {
    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config =
        ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .expect("valid TLS protocol versions")
            .with_root_certificates(roots)
            .with_no_client_auth();
    TlsConnector::from(Arc::new(config))
}

async fn connect_mcs() -> Result<TlsStream<TcpStream>> {
    let tcp = tokio::time::timeout(
        Duration::from_secs(15),
        TcpStream::connect((MCS_HOST, MCS_PORT)),
    )
    .await
    .context("MCS TCP connect timed out")?
    .context("MCS TCP connect failed")?;
    let _ = tcp.set_nodelay(true);

    let connector = build_tls_connector();
    let server_name = ServerName::try_from(MCS_HOST.to_string())
        .map_err(|e| anyhow!("invalid MCS server name: {e}"))?;
    let tls = tokio::time::timeout(Duration::from_secs(15), connector.connect(server_name, tcp))
        .await
        .context("MCS TLS handshake timed out")?
        .context("MCS TLS handshake failed")?;
    Ok(tls)
}

fn encode_varint32(mut x: usize) -> Vec<u8> {
    if x == 0 {
        return vec![0];
    }
    let mut out = Vec::with_capacity(5);
    while x != 0 {
        let mut b = (x & 0x7F) as u8;
        x >>= 7;
        if x != 0 {
            b |= 0x80;
        }
        out.push(b);
    }
    out
}

async fn read_varint32<R: AsyncReadExt + Unpin>(reader: &mut R) -> Result<usize> {
    let mut res: usize = 0;
    let mut shift: u32 = 0;
    loop {
        let b = reader.read_u8().await?;
        res |= ((b & 0x7F) as usize) << shift;
        if (b & 0x80) == 0 {
            return Ok(res);
        }
        shift += 7;
        if shift > 35 {
            return Err(anyhow!("corrupt MCS varint32"));
        }
    }
}

async fn write_packet<W: AsyncWriteExt + Unpin, M: Message>(
    writer: &mut W,
    tag: u8,
    msg: &M,
    include_version: bool,
) -> Result<()> {
    let payload = msg.encode_to_vec();
    let len_bytes = encode_varint32(payload.len());
    let mut frame = Vec::with_capacity(2 + len_bytes.len() + payload.len());
    if include_version {
        frame.push(MCS_VERSION);
    }
    frame.push(tag);
    frame.extend_from_slice(&len_bytes);
    frame.extend_from_slice(&payload);
    writer.write_all(&frame).await?;
    writer.flush().await?;
    Ok(())
}

async fn read_raw_packet<R: AsyncReadExt + Unpin>(
    reader: &mut R,
    first_packet: bool,
) -> Result<(u8, Vec<u8>)> {
    let tag = if first_packet {
        let mut hdr = [0u8; 2];
        reader.read_exact(&mut hdr).await?;
        let version = hdr[0];
        if version < MCS_VERSION && version != 38 {
            return Err(anyhow!("unsupported MCS protocol version {version}"));
        }
        hdr[1]
    } else {
        reader.read_u8().await?
    };

    let size = read_varint32(reader).await?;
    if size > 4 * 1024 * 1024 {
        return Err(anyhow!("MCS packet too large: {size} bytes"));
    }
    let mut buf = vec![0u8; size];
    reader.read_exact(&mut buf).await?;
    Ok((tag, buf))
}

/// Runs a single MCS TLS session until disconnect, error, or shutdown/reload signal.
pub async fn run_mcs_session(
    creds: &FcmCredentials,
    received_persistent_ids: &[String],
    mut stop_rx: watch::Receiver<bool>,
    mut on_event: impl FnMut(McsOutput),
) -> Result<()> {
    let mut stream = connect_mcs().await?;
    tracing::debug!("Connected to MCS endpoint {MCS_HOST}:{MCS_PORT}");

    let android_id_num: u64 = creds
        .gcm
        .android_id
        .parse()
        .context("invalid gcm.android_id")?;

    let login = LoginRequest {
        id: CHROME_VERSION.to_string(),
        domain: "mcs.android.com".to_string(),
        user: creds.gcm.android_id.clone(),
        resource: creds.gcm.android_id.clone(),
        auth_token: creds.gcm.security_token.clone(),
        device_id: Some(format!("android-{android_id_num:x}")),
        setting: vec![Setting {
            name: "new_vc".to_string(),
            value: "1".to_string(),
        }],
        received_persistent_id: received_persistent_ids.to_vec(),
        adaptive_heartbeat: Some(false),
        heartbeat_stat: Some(HeartbeatStat {
            ip: String::new(),
            timeout: true,
            interval_ms: 10_000,
        }),
        use_rmq2: Some(true),
        auth_service: Some(AUTH_SERVICE_ANDROID_ID),
        network_type: Some(1),
    };

    write_packet(&mut stream, TAG_LOGIN_REQUEST, &login, true).await?;
    tracing::debug!("Sent MCS LoginRequest");

    let mut first_recv = true;
    let mut input_stream_id: i32 = 0;
    let mut last_reported_stream_id: i32 = -1;
    let mut awaiting_heartbeat_ack = false;

    loop {
        let idle_timeout = if awaiting_heartbeat_ack {
            Duration::from_secs(HEARTBEAT_TIMEOUT_SECS)
        } else {
            Duration::from_secs(CLIENT_HEARTBEAT_SECS)
        };

        tokio::select! {
            _ = stop_rx.changed() => {
                if *stop_rx.borrow() {
                    tracing::debug!("MCS session stopping cleanly on signal");
                    return Ok(());
                }
            }
            res = tokio::time::timeout(idle_timeout, read_raw_packet(&mut stream, first_recv)) => {
                match res {
                    Err(_elapsed) => {
                        if awaiting_heartbeat_ack {
                            return Err(anyhow!("MCS heartbeat ack timed out (network sleep/drop)"));
                        }
                        let mut ping = HeartbeatPing::default();
                        if last_reported_stream_id != input_stream_id {
                            last_reported_stream_id = input_stream_id;
                            ping.last_stream_id_received = Some(input_stream_id);
                        }
                        write_packet(&mut stream, TAG_HEARTBEAT_PING, &ping, false).await?;
                        awaiting_heartbeat_ack = true;
                        tracing::debug!("Sent MCS HeartbeatPing");
                    }
                    Ok(Err(e)) => {
                        return Err(e).context("MCS read error");
                    }
                    Ok(Ok((tag, buf))) => {
                        first_recv = false;
                        awaiting_heartbeat_ack = false;
                        input_stream_id += 1;

                        match tag {
                            TAG_LOGIN_RESPONSE => {
                                let resp = LoginResponse::decode(&buf[..])?;
                                if let Some(err) = resp.error {
                                    return Err(anyhow!(
                                        "MCS LoginResponse error code={} msg={:?}",
                                        err.code,
                                        err.message
                                    ));
                                }
                                if let Some(ts) = resp.server_timestamp {
                                    record_server_unix_ms(ts);
                                }
                                tracing::info!("Logged in to Google MCS push stream");
                                on_event(McsOutput::Connected);
                            }
                            TAG_HEARTBEAT_PING => {
                                let _ping = HeartbeatPing::decode(&buf[..]).ok();
                                let mut ack = HeartbeatAck::default();
                                if last_reported_stream_id != input_stream_id {
                                    last_reported_stream_id = input_stream_id;
                                    ack.last_stream_id_received = Some(input_stream_id);
                                }
                                write_packet(&mut stream, TAG_HEARTBEAT_ACK, &ack, false).await?;
                                tracing::debug!("Responded to MCS HeartbeatPing");
                            }
                            TAG_HEARTBEAT_ACK => {
                                tracing::debug!("Received MCS HeartbeatAck");
                            }
                            TAG_CLOSE => {
                                let _ = Close::decode(&buf[..]);
                                return Err(anyhow!("MCS server sent Close"));
                            }
                            TAG_STREAM_ERROR_STANZA => {
                                let err = StreamErrorStanza::decode(&buf[..]).ok();
                                return Err(anyhow!("MCS StreamErrorStanza: {err:?}"));
                            }
                            TAG_IQ_STANZA => {
                                let _ = IqStanza::decode(&buf[..]);
                            }
                            TAG_DATA_MESSAGE_STANZA => {
                                let stanza = DataMessageStanza::decode(&buf[..])?;
                                let pid = stanza.persistent_id.clone();

                                // Resilient handling: one malformed push NEVER kills the listener.
                                match handle_data_stanza(creds, &stanza) {
                                    Ok(Some(payload)) => {
                                        on_event(McsOutput::Push {
                                            payload: Box::new(payload),
                                            persistent_id: pid.clone(),
                                        });
                                    }
                                    Ok(None) => {
                                        if let Some(p) = pid.clone() {
                                            on_event(McsOutput::SkippedPersistentId(p));
                                        }
                                    }
                                    Err(_) => {
                                        tracing::warn!(
                                            "Skipping undecryptable or malformed MCS push"
                                        );
                                        if let Some(p) = pid.clone() {
                                            on_event(McsOutput::SkippedPersistentId(p));
                                        }
                                    }
                                }

                                // Always send SelectiveAck so server stops replaying this message!
                                if let Some(p) = pid.filter(|s| !s.is_empty()) {
                                    let sa = SelectiveAck { id: vec![p.clone()] };
                                    let iq = IqStanza {
                                        rmq_id: None,
                                        r#type: IQ_TYPE_SET,
                                        id: String::new(),
                                        extension: Some(Extension {
                                            id: MCS_SELECTIVE_ACK_ID,
                                            data: sa.encode_to_vec(),
                                        }),
                                        persistent_id: None,
                                        stream_id: None,
                                        last_stream_id_received: None,
                                    };
                                    write_packet(&mut stream, TAG_IQ_STANZA, &iq, false).await?;
                                    tracing::debug!("Sent MCS SelectiveAck");
                                }
                            }
                            other => {
                                tracing::debug!("Ignoring unhandled MCS packet tag={other}");
                            }
                        }
                    }
                }
            }
        }
    }
}

fn app_data_get<'a>(stanza: &'a DataMessageStanza, key: &str) -> Option<&'a str> {
    stanza
        .app_data
        .iter()
        .find(|kv| kv.key.eq_ignore_ascii_case(key))
        .map(|kv| kv.value.as_str())
}

fn handle_data_stanza(
    creds: &FcmCredentials,
    stanza: &DataMessageStanza,
) -> Result<Option<MfaPushPayload>> {
    if app_data_get(stanza, "message_type") == Some("deleted_messages") {
        return Ok(None);
    }

    let crypto_key =
        app_data_get(stanza, "crypto-key").ok_or_else(|| anyhow!("missing crypto-key app_data"))?;
    let encryption =
        app_data_get(stanza, "encryption").ok_or_else(|| anyhow!("missing encryption app_data"))?;
    let raw_data = stanza
        .raw_data
        .as_deref()
        .filter(|b| !b.is_empty())
        .ok_or_else(|| anyhow!("empty raw_data in DataMessageStanza"))?;

    let decrypted = decrypt_aesgcm(
        &creds.keys.private,
        &creds.keys.secret,
        crypto_key,
        encryption,
        raw_data,
    )?;

    let root: serde_json::Value =
        serde_json::from_slice(&decrypted).context("decrypted push payload is not valid JSON")?;
    let data_obj = root
        .get("data")
        .and_then(|v| v.as_object())
        .or_else(|| root.as_object())
        .cloned()
        .ok_or_else(|| anyhow!("decrypted push payload is not a JSON object"))?;

    tracing::debug!("Received a push message");
    Ok(Some(MfaPushPayload::from_json_map(data_obj)))
}
