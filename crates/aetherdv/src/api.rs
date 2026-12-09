//! Local API: JSON-RPC 2.0 over WebSocket (subset of `spec/api/aether-api-v0`).
//!
//! The first request on a connection must be `system.hello` with the token
//! from the token file. Events are JSON-RPC notifications:
//! `{"jsonrpc":"2.0","method":"event","params":{"cursor":N,"topic":"chat","data":{...}}}`.

use std::net::SocketAddr;

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

use crate::engine::{
    ApiError, Cmd, DiagCmd, EngineHandle, Ics309, LogCmd, LogQuery, MsgCmd, PosCmd, RouteCmd,
    E_INVALID,
};

pub const API_VERSION: &str = "0.1.0";
const E_METHOD: i64 = -32601;
const E_PARSE: i64 = -32700;
const E_UNAUTH: i64 = 1401;
const E_VERSION: i64 = 1426;

/// Bind and serve in the background; returns the bound address.
pub async fn serve(
    listen: &str,
    token: String,
    engine: EngineHandle,
) -> std::io::Result<SocketAddr> {
    let l = TcpListener::bind(listen).await?;
    let addr = l.local_addr()?;
    tokio::spawn(async move {
        while let Ok((sock, _)) = l.accept().await {
            let (token, engine) = (token.clone(), engine.clone());
            tokio::spawn(async move {
                if let Ok(ws) = tokio_tungstenite::accept_async(sock).await {
                    session(ws, token, engine).await;
                }
            });
        }
    });
    Ok(addr)
}

fn ok(id: &Value, result: Value) -> Message {
    Message::text(json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string())
}

fn err(id: &Value, e: ApiError) -> Message {
    Message::text(
        json!({ "jsonrpc": "2.0", "id": id, "error": { "code": e.code, "message": e.message } })
            .to_string(),
    )
}

fn s(params: &Value, k: &str) -> Result<String, ApiError> {
    params
        .get(k)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| ApiError::new(E_INVALID, format!("missing string parameter '{k}'")))
}

/// `tcpPort`, 1 to 65535; ratflectors default to 9000.
fn tcp_port(params: &Value) -> Result<u16, ApiError> {
    match params.get("tcpPort") {
        None | Some(Value::Null) => Ok(9000),
        Some(v) => v
            .as_u64()
            .and_then(|n| u16::try_from(n).ok())
            .filter(|&n| n > 0)
            .ok_or_else(|| ApiError::new(E_INVALID, "tcpPort: a number from 1 to 65535")),
    }
}

fn opt_s(params: &Value, k: &str) -> Option<String> {
    params.get(k).and_then(Value::as_str).map(str::to_string)
}

fn obj(params: &Value, k: &str) -> Result<Option<serde_json::Map<String, Value>>, ApiError> {
    match params.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(m)) => Ok(Some(m.clone())),
        Some(_) => Err(ApiError::new(E_INVALID, format!("'{k}' must be an object"))),
    }
}

/// `log.entries` and `log.export`: `from` and `to` in Unix ms, optional
/// `port` and `positions`; the export adds the form fields.
fn log_cmd(method: &str, params: &Value) -> Result<LogCmd, ApiError> {
    let ms = |k: &str| {
        params
            .get(k)
            .and_then(Value::as_i64)
            .ok_or_else(|| ApiError::new(E_INVALID, format!("{k}: a time in Unix milliseconds")))
    };
    let q = LogQuery {
        from: ms("from")?,
        to: ms("to")?,
        port: opt_s(params, "port").filter(|p| !p.is_empty()),
        positions: params
            .get("positions")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    };
    if method == "log.entries" {
        return Ok(LogCmd::Entries(q));
    }
    let form = Ics309 {
        incident: opt_s(params, "incident").unwrap_or_default(),
        operational_period: opt_s(params, "operationalPeriod"),
        operator_name: opt_s(params, "operatorName").unwrap_or_default(),
        prepared_by: opt_s(params, "preparedBy").unwrap_or_default(),
        utc_offset_min: params
            .get("utcOffsetMin")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .clamp(-14 * 60, 14 * 60) as i32,
    };
    Ok(LogCmd::Export(q, form))
}

fn msg_cmd(method: &str, params: &Value) -> Result<MsgCmd, ApiError> {
    Ok(match method {
        "forms.listTemplates" => MsgCmd::Templates,
        "messages.list" => MsgCmd::List {
            folder: opt_s(params, "folder").filter(|f| f != "all"),
            limit: params.get("limit").and_then(Value::as_u64).unwrap_or(100) as u32,
            offset: params.get("offset").and_then(Value::as_u64).unwrap_or(0) as u32,
        },
        "messages.get" => MsgCmd::Get {
            id: s(params, "id")?,
        },
        "messages.events" => MsgCmd::Events {
            id: s(params, "id")?,
        },
        "messages.createDraft" => MsgCmd::CreateDraft {
            form_id: s(params, "formId")?,
            fields: obj(params, "fields")?.unwrap_or_default(),
            dst: opt_s(params, "dst"),
        },
        "messages.updateDraft" => MsgCmd::UpdateDraft {
            id: s(params, "id")?,
            fields: obj(params, "fields")?,
            dst: opt_s(params, "dst"),
        },
        "messages.send" | "messages.retry" => MsgCmd::Send {
            id: s(params, "id")?,
            port: opt_s(params, "portId"),
        },
        "messages.cancel" => MsgCmd::Cancel {
            id: s(params, "id")?,
        },
        "messages.relaySettings" => MsgCmd::RelayGet,
        "messages.setRelay" => MsgCmd::RelaySet(params.clone()),
        _ => {
            return Err(ApiError::new(
                E_METHOD,
                format!("method not found: {method}"),
            ))
        }
    })
}

async fn ask(
    engine: &EngineHandle,
    make: impl FnOnce(oneshot::Sender<Result<Value, ApiError>>) -> Cmd,
) -> Result<Value, ApiError> {
    let (tx, rx) = oneshot::channel();
    engine
        .cmd
        .send(make(tx))
        .await
        .map_err(|_| ApiError::new(-32603, "engine stopped"))?;
    rx.await
        .map_err(|_| ApiError::new(-32603, "engine stopped"))?
}

async fn session(
    ws: tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>,
    token: String,
    engine: EngineHandle,
) {
    let (mut sink, mut stream) = ws.split();
    let (out_tx, mut out_rx) = mpsc::channel::<Message>(1024);
    let writer = tokio::spawn(async move {
        while let Some(m) = out_rx.recv().await {
            if sink.send(m).await.is_err() {
                break;
            }
        }
    });
    let mut authed = false;
    let mut subscribed = false;
    while let Some(Ok(msg)) = stream.next().await {
        let text = match msg {
            Message::Text(t) => t.to_string(),
            Message::Close(_) => break,
            _ => continue,
        };
        let req: Value = match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(_) => {
                let _ = out_tx
                    .send(err(&Value::Null, ApiError::new(E_PARSE, "parse error")))
                    .await;
                continue;
            }
        };
        let id = req.get("id").cloned().unwrap_or(Value::Null);
        let method = req
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let params = req.get("params").cloned().unwrap_or(json!({}));
        if !authed && method != "system.hello" {
            let _ = out_tx
                .send(err(
                    &id,
                    ApiError::new(E_UNAUTH, "call system.hello with the token first"),
                ))
                .await;
            continue;
        }
        let result: Result<Value, ApiError> = match method.as_str() {
            "system.hello" => {
                let client_major = params
                    .get("apiVersion")
                    .and_then(Value::as_str)
                    .and_then(|v| v.split('.').next().map(str::to_string));
                if params.get("token").and_then(Value::as_str) != Some(token.as_str()) {
                    Err(ApiError::new(E_UNAUTH, "bad token"))
                } else if client_major.as_deref() != API_VERSION.split('.').next() {
                    Err(ApiError::new(
                        E_VERSION,
                        format!("API major version mismatch: engine {API_VERSION}"),
                    ))
                } else {
                    authed = true;
                    ask(&engine, Cmd::Hello).await
                }
            }
            "ports.list" => ask(&engine, Cmd::Ports).await,
            "stations.list" => ask(&engine, Cmd::Stations).await,
            "chat.send" => match (s(&params, "portId"), s(&params, "dst"), s(&params, "body")) {
                (Ok(port), Ok(dst), Ok(body)) => {
                    ask(&engine, |reply| Cmd::ChatSend {
                        port,
                        dst,
                        body,
                        reply,
                    })
                    .await
                }
                (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => Err(e),
            },
            "chat.history" => {
                let port = params
                    .get("portId")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let limit = params.get("limit").and_then(Value::as_u64).unwrap_or(100) as u32;
                ask(&engine, |reply| Cmd::ChatHistory { port, limit, reply }).await
            }
            "stations.ping" => match (s(&params, "portId"), s(&params, "callsign")) {
                (Ok(port), Ok(callsign)) => {
                    ask(&engine, |reply| Cmd::Ping {
                        port,
                        callsign,
                        reply,
                    })
                    .await
                }
                (Err(e), _) | (_, Err(e)) => Err(e),
            },
            "stations.queryCapabilities" => match (s(&params, "portId"), s(&params, "callsign")) {
                (Ok(port), Ok(callsign)) => {
                    ask(&engine, |reply| Cmd::QueryCapabilities {
                        port,
                        callsign,
                        reply,
                    })
                    .await
                }
                (Err(e), _) | (_, Err(e)) => Err(e),
            },
            "transfers.sendFile" => {
                match (s(&params, "portId"), s(&params, "peer"), s(&params, "path")) {
                    (Ok(port), Ok(peer), Ok(path)) => {
                        let confirm_reflector = params
                            .get("confirmReflector")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        ask(&engine, |reply| Cmd::SendFile {
                            port,
                            peer,
                            path: path.into(),
                            confirm_reflector,
                            reply,
                        })
                        .await
                    }
                    (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => Err(e),
                }
            }
            "transfers.sendData" => {
                match (
                    s(&params, "portId"),
                    s(&params, "peer"),
                    s(&params, "name"),
                    s(&params, "contentBase64"),
                ) {
                    (Ok(port), Ok(peer), Ok(name), Ok(b64)) => {
                        use base64::Engine as _;
                        match base64::engine::general_purpose::STANDARD.decode(b64.as_bytes()) {
                            Err(e) => Err(ApiError::new(E_INVALID, format!("contentBase64: {e}"))),
                            Ok(data) => {
                                let confirm_reflector = params
                                    .get("confirmReflector")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false);
                                ask(&engine, |reply| Cmd::SendData {
                                    port,
                                    peer,
                                    name,
                                    data,
                                    confirm_reflector,
                                    reply,
                                })
                                .await
                            }
                        }
                    }
                    (Err(e), ..) | (_, Err(e), ..) | (_, _, Err(e), _) | (.., Err(e)) => Err(e),
                }
            }
            "ports.setPieceBytes" => match (
                s(&params, "id"),
                params.get("bytes").and_then(Value::as_u64),
            ) {
                (Ok(port), Some(bytes)) => {
                    ask(&engine, |reply| Cmd::SetPieceBytes {
                        port,
                        bytes: bytes as usize,
                        reply,
                    })
                    .await
                }
                (Err(e), _) => Err(e),
                (_, None) => Err(ApiError::new(E_INVALID, "bytes: a number is required")),
            },
            "ports.setLink" => match (s(&params, "id"), s(&params, "mode")) {
                (Ok(port), Ok(mode)) => {
                    ask(&engine, |reply| Cmd::SetLink { port, mode, reply }).await
                }
                (Err(e), _) | (_, Err(e)) => Err(e),
            },
            "ports.setChatSends" => match (
                s(&params, "id"),
                params.get("sends").and_then(Value::as_u64),
            ) {
                (Ok(port), Some(n)) if n <= 3 => {
                    let sends = n as u32;
                    ask(&engine, |reply| Cmd::SetChatSends { port, sends, reply }).await
                }
                (Err(e), _) => Err(e),
                (_, _) => Err(ApiError::new(E_INVALID, "sends: 0 to 3 is required")),
            },
            "chat.resend" => match params.get("id").and_then(Value::as_i64) {
                Some(id) => ask(&engine, |reply| Cmd::ChatResend { id, reply }).await,
                None => Err(ApiError::new(E_INVALID, "id: a chat line id is required")),
            },
            "chat.cancel" => match (
                s(&params, "portId"),
                params.get("id").and_then(Value::as_i64),
            ) {
                (Ok(port), Some(id)) => {
                    ask(&engine, |reply| Cmd::ChatCancel { port, id, reply }).await
                }
                (Err(e), _) => Err(e),
                (_, None) => Err(ApiError::new(E_INVALID, "id: a chat line id is required")),
            },
            "transfers.list" => {
                let include_finished = params
                    .get("includeFinished")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let limit = params.get("limit").and_then(Value::as_u64).unwrap_or(500) as u32;
                ask(&engine, |reply| Cmd::Transfers {
                    include_finished,
                    limit,
                    reply,
                })
                .await
            }
            "ratflectors.add" => {
                match (s(&params, "name"), s(&params, "host"), tcp_port(&params)) {
                    (Ok(name), Ok(host), Ok(tcp_port)) => {
                        let rfl = crate::engine::RatflectorSpec {
                            name,
                            host,
                            tcp_port,
                            password: opt_s(&params, "password"),
                        };
                        ask(&engine, |reply| Cmd::RatflectorAdd { rfl, reply }).await
                    }
                    (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => Err(e),
                }
            }
            "ratflectors.edit" => match (s(&params, "id"), s(&params, "host"), tcp_port(&params)) {
                // Absent: keep the password; null or "": remove it.
                (Ok(id), Ok(host), Ok(tcp_port)) => match params.get("password") {
                    Some(v) if !(v.is_string() || v.is_null()) => {
                        Err(ApiError::new(E_INVALID, "password: a string or null"))
                    }
                    v => {
                        let password = v.map(|v| v.as_str().map(str::to_string));
                        ask(&engine, |reply| Cmd::RatflectorEdit {
                            id,
                            host,
                            tcp_port,
                            password,
                            reply,
                        })
                        .await
                    }
                },
                (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => Err(e),
            },
            "ratflectors.remove" => match s(&params, "id") {
                Ok(id) => ask(&engine, |reply| Cmd::RatflectorRemove { id, reply }).await,
                Err(e) => Err(e),
            },
            "ratflectors.list" => ask(&engine, Cmd::Ratflectors).await,
            "ratflectors.setEnabled" => match (
                s(&params, "id"),
                params.get("enabled").and_then(Value::as_bool),
            ) {
                (Ok(id), Some(enabled)) => {
                    ask(&engine, |reply| Cmd::RatflectorSetEnabled {
                        id,
                        enabled,
                        reply,
                    })
                    .await
                }
                (Err(e), _) => Err(e),
                (_, None) => Err(ApiError::new(E_INVALID, "enabled: true or false")),
            },
            "transfers.cancel" => match s(&params, "id") {
                Ok(id) => ask(&engine, |reply| Cmd::CancelTransfer { id, reply }).await,
                Err(e) => Err(e),
            },
            "ports.confirmRoute" | "ports.verifyRoute" | "ports.applyRoute" | "ports.pause"
            | "ports.resume" | "diag.repeaterCheck" => match s(&params, "id") {
                Ok(port) => {
                    let confirm = params
                        .get("confirm")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let minutes = params
                        .get("minutes")
                        .and_then(Value::as_u64)
                        .map(|m| m.clamp(1, 24 * 60) as u32);
                    let c = match method.as_str() {
                        "ports.confirmRoute" => RouteCmd::Confirm { port },
                        "ports.verifyRoute" => RouteCmd::Verify { port },
                        "ports.applyRoute" => RouteCmd::Apply { port, confirm },
                        "ports.pause" => RouteCmd::Pause { port, minutes },
                        "ports.resume" => RouteCmd::Resume { port },
                        _ => RouteCmd::AccessCheck { port },
                    };
                    ask(&engine, |reply| Cmd::Route(c, reply)).await
                }
                Err(e) => Err(e),
            },
            "ports.useRepeater" | "ports.saveRepeater" | "ports.removeRepeater" => {
                match (s(&params, "id"), s(&params, "repeater")) {
                    (Ok(port), Ok(repeater)) => {
                        let scope = opt_s(&params, "scope").unwrap_or_else(|| "repeater".into());
                        let c = match method.as_str() {
                            "ports.useRepeater" => RouteCmd::UseRepeater {
                                port,
                                repeater,
                                scope,
                            },
                            "ports.saveRepeater" => RouteCmd::SaveRepeater {
                                port,
                                repeater,
                                scope,
                                name: opt_s(&params, "name"),
                            },
                            _ => RouteCmd::RemoveRepeater {
                                port,
                                repeater,
                                scope,
                            },
                        };
                        ask(&engine, |reply| Cmd::Route(c, reply)).await
                    }
                    (Err(e), _) | (_, Err(e)) => Err(e),
                }
            }
            "ports.readRadioMode" | "ports.setRadioMode" => match s(&params, "id") {
                Ok(port) => {
                    let set = if method == "ports.setRadioMode" {
                        match params.get("fastData").and_then(Value::as_bool) {
                            Some(b) => Some(b),
                            None => {
                                let _ = out_tx
                                    .send(err(
                                        &id,
                                        ApiError::new(
                                            E_INVALID,
                                            "missing boolean parameter 'fastData'",
                                        ),
                                    ))
                                    .await;
                                continue;
                            }
                        }
                    } else {
                        None
                    };
                    let confirm = params
                        .get("confirm")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    ask(&engine, |reply| Cmd::RadioMode {
                        port,
                        set,
                        confirm,
                        reply,
                    })
                    .await
                }
                Err(e) => Err(e),
            },
            "stations.positions" => {
                let c = PosCmd::List {
                    callsign: opt_s(&params, "callsign"),
                    since: params.get("since").and_then(Value::as_i64),
                };
                ask(&engine, |reply| Cmd::Position(c, reply)).await
            }
            "stations.sendPosition" => match s(&params, "portId") {
                Ok(port) => {
                    let c = PosCmd::Send {
                        port,
                        format: opt_s(&params, "format"),
                    };
                    ask(&engine, |reply| Cmd::Position(c, reply)).await
                }
                Err(e) => Err(e),
            },
            "position.settings" => {
                ask(&engine, |reply| Cmd::Position(PosCmd::Settings, reply)).await
            }
            "position.reset" => ask(&engine, |reply| Cmd::Position(PosCmd::Reset, reply)).await,
            "position.configure" => {
                let c = PosCmd::Configure {
                    gps: params.get("gps").cloned().unwrap_or(Value::Null),
                    position: params.get("position").cloned().unwrap_or(Value::Null),
                };
                ask(&engine, |reply| Cmd::Position(c, reply)).await
            }
            "diag.captureStart" | "diag.captureStop" | "diag.events" | "diag.supportBundle"
            | "diag.testStart" | "diag.testMark" | "diag.testFinish" | "diag.testStatus" => {
                let c = match method.as_str() {
                    "diag.testStart" => Ok(DiagCmd::TestStart {
                        description: opt_s(&params, "description").unwrap_or_default(),
                    }),
                    "diag.testMark" => s(&params, "text").map(|text| DiagCmd::TestMark { text }),
                    "diag.testFinish" => Ok(DiagCmd::TestFinish),
                    "diag.testStatus" => Ok(DiagCmd::TestStatus),
                    "diag.captureStart" => {
                        s(&params, "portId").map(|port| DiagCmd::CaptureStart { port })
                    }
                    "diag.captureStop" => s(&params, "captureId")
                        .or_else(|_| s(&params, "portId"))
                        .map(|id| DiagCmd::CaptureStop { id }),
                    "diag.events" => Ok(DiagCmd::Events {
                        before_id: params.get("beforeId").and_then(Value::as_i64),
                        limit: params.get("limit").and_then(Value::as_u64).unwrap_or(200) as u32,
                    }),
                    _ => Ok(DiagCmd::SupportBundle {
                        include_captures: params
                            .get("includeCaptures")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                    }),
                };
                match c {
                    Ok(c) => ask(&engine, |reply| Cmd::Diag(c, reply)).await,
                    Err(e) => Err(e),
                }
            }
            "log.entries" | "log.export" => match log_cmd(&method, &params) {
                Ok(c) => ask(&engine, |reply| Cmd::Log(c, reply)).await,
                Err(e) => Err(e),
            },
            m if m.starts_with("messages.") || m == "forms.listTemplates" => {
                match msg_cmd(m, &params) {
                    Ok(c) => ask(&engine, |reply| Cmd::Message(c, reply)).await,
                    Err(e) => Err(e),
                }
            }
            "events.subscribe" => {
                let topics: Vec<String> = params
                    .get("topics")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|t| t.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                if !subscribed {
                    subscribed = true;
                    let mut rx = engine.events.subscribe();
                    let tx = out_tx.clone();
                    tokio::spawn(async move {
                        loop {
                            match rx.recv().await {
                                Ok(ev) => {
                                    if !topics.is_empty() && !topics.iter().any(|t| t == ev.topic) {
                                        continue;
                                    }
                                    let n = json!({ "jsonrpc": "2.0", "method": "event", "params": ev });
                                    if tx.send(Message::text(n.to_string())).await.is_err() {
                                        break;
                                    }
                                }
                                Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                                    let n = json!({ "jsonrpc": "2.0", "method": "event", "params": { "topic": "lagged", "data": { "missed": n } } });
                                    let _ = tx.send(Message::text(n.to_string())).await;
                                }
                                Err(_) => break,
                            }
                        }
                    });
                }
                Ok(json!({ "subscribed": true }))
            }
            _ => Err(ApiError::new(
                E_METHOD,
                format!("method not found: {method}"),
            )),
        };
        let reply = match result {
            Ok(v) => ok(&id, v),
            Err(e) => err(&id, e),
        };
        if out_tx.send(reply).await.is_err() {
            break;
        }
    }
    writer.abort();
}
