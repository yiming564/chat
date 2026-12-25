use anyhow::{Result, ensure};
use axum::{
    Router, body,
    extract::{
        DefaultBodyLimit, State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use chat_protocol::{api::*, *};
use std::{fmt, net::SocketAddr, time::Duration};

use crate::{App, auth::Session};
use tokio::{net::TcpListener, signal, sync::broadcast::error::RecvError};

#[derive(Debug)]
struct Failure(StatusCode, &'static str);
impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.1)
    }
}
impl std::error::Error for Failure {}
pub fn unauthorized() -> anyhow::Error {
    Failure(
        StatusCode::UNAUTHORIZED,
        "authentication required or device inactive",
    )
    .into()
}
pub fn conflict(msg: &'static str) -> anyhow::Error {
    Failure(StatusCode::CONFLICT, msg).into()
}
pub fn invalid(message: &'static str) -> anyhow::Error {
    Failure(StatusCode::BAD_REQUEST, message).into()
}
pub fn unavailable(message: &'static str) -> anyhow::Error {
    Failure(StatusCode::SERVICE_UNAVAILABLE, message).into()
}
pub fn missing() -> anyhow::Error {
    Failure(StatusCode::NOT_FOUND, "record unavailable").into()
}
pub fn limit() -> anyhow::Error {
    Failure(StatusCode::TOO_MANY_REQUESTS, "rate limit reached").into()
}

fn reply(status: StatusCode, data: Vec<u8>) -> Response {
    (
        status,
        [
            (header::CONTENT_TYPE, MEDIA),
            (header::CACHE_CONTROL, "no-store"),
        ],
        data,
    )
        .into_response()
}

fn error(e: anyhow::Error) -> Response {
    let (code, msg) = if let Some(f) = e.downcast_ref::<Failure>() {
        (f.0, f.1)
    } else if let Some(db) = e.downcast_ref::<sqlx::Error>() {
        if db
            .as_database_error()
            .is_some_and(|e| e.is_unique_violation())
        {
            (StatusCode::CONFLICT, "already exists")
        } else {
            tracing::error!(code=?db.as_database_error().and_then(|d|d.code()),"database request failed");
            (StatusCode::SERVICE_UNAVAILABLE, "database unavailable")
        }
    } else if e.is::<redis::RedisError>() {
        (StatusCode::SERVICE_UNAVAILABLE, "session store unavailable")
    } else {
        (
            StatusCode::BAD_REQUEST,
            "invalid request or unauthorized operation",
        )
    };
    reply(
        code,
        pack(Fault {
            message: msg.into(),
        }),
    )
}

fn bearer(headers: &HeaderMap) -> Result<Token> {
    let auth = headers
        .get(header::AUTHORIZATION)
        .and_then(|s| s.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .ok_or_else(unauthorized)?;
    let bytes: [u8; 32] = parse_bytes(auth)
        .map_err(|_| unauthorized())?
        .try_into()
        .map_err(|_| unauthorized())?;
    Ok(bytes.into())
}

async fn rpc(
    State(app): State<App>,
    headers: HeaderMap,
    body: Result<body::Bytes, axum::extract::rejection::BytesRejection>,
) -> Response {
    let result = async {
        ensure!(
            headers
                .get(header::CONTENT_TYPE)
                .is_some_and(|v| v == MEDIA),
            Failure(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "expected application/cbor"
            )
        );
        let body = body.map_err(|_| {
            Failure(
                StatusCode::PAYLOAD_TOO_LARGE,
                "unreadable or oversized frame",
            )
        })?;
        let call = unpack(&body)?;
        let data = dispatch(&app, &headers, call).await?;
        ensure!(data.len() <= MAX_FRAME, "oversized reply");
        Ok(reply(StatusCode::OK, data))
    }
    .await;
    result.unwrap_or_else(error)
}

async fn dispatch(app: &App, headers: &HeaderMap, call: Call) -> Result<Vec<u8>> {
    match call {
        Call::Challenge(login) => {
            app.throttle("challenge", 12000, 60).await?;
            return Ok(pack(app.challenge(login).await?));
        }
        Call::Authenticate(signed) => return Ok(pack(app.authenticate(*signed).await?)),
        Call::Settings => return Ok(pack(&app.settings)),
        Call::RequestOtp(email, invitation) => {
            app.throttle("mail", 240, 60).await?;
            return Ok(pack(app.request_otp(email, invitation).await?));
        }
        Call::VerifyOtp(token, code) => return Ok(pack(app.verify_otp(token, &code).await?)),
        Call::Register(request) => {
            app.throttle("registration", 240, 60).await?;
            app.register(*request).await?;
            return Ok(pack(()));
        }
        _ => {}
    }
    let s = app.authorize(bearer(headers)?).await?;
    match call {
        Call::Vault => {
            s.password()?;
            return Ok(pack(app.vault(s.user).await?));
        }
        Call::Rewrap(expected, next) => app.rewrap(s, expected, *next).await?,
        Call::Remember(request) => return Ok(pack(app.remember(s, *request).await?)),
        Call::StageGrants(id, parts) => app.stage(s, id, &parts).await?,
        Call::Directory(cursors) => return Ok(pack(app.directories(s, cursors).await?)),
        Call::Grant(head) => return Ok(pack(app.grant(s, head).await?)),
        Call::Update(update) => app.update_devices(s, *update).await?,
        other => {
            s.device()?;
            return device(app, s, other).await;
        }
    }
    Ok(pack(()))
}

async fn device(app: &App, s: Session, call: Call) -> Result<Vec<u8>> {
    let value = match call {
        Call::Profile(profile) => unit(app.profile(s, *profile).await?),
        Call::Kick(device) => unit(app.kick(s, device).await?),
        Call::Lookup(name) => pack(app.lookup(&name).await?),
        Call::Profiles(ids) => pack(app.profiles(ids).await?),
        Call::Inventory => pack(app.inventory(s).await?),
        Call::Refill(keys) => unit(app.refill(s, keys).await?),
        Call::Claim(room, devices) => pack(app.claim(s, room, devices).await?),
        Call::Rooms(after) => pack(app.rooms(s, after).await?),
        Call::Events(id, after) => pack(app.events(s, id, after).await?),
        Call::ChangeRoom(event) => pack(app.change_room(s, *event).await?),
        Call::Stage(id, parts) => unit(app.stage(s, id, &parts).await?),
        Call::Post(message, certificate, parts) => {
            unit(app.post(s, *message, certificate, None, parts).await?)
        }
        Call::UploadStatus(file) => pack(app.upload_status(s, file).await?),
        Call::PutChunk(file, index, data) => unit(app.put_chunk(s, file, index, data).await?),
        Call::Download(message, index) => pack(app.download(s, message, index).await?),
        Call::PostAttachment(message, certificate, file, parts) => unit(
            app.post(s, *message, certificate, Some(file), parts)
                .await?,
        ),
        Call::Pull(after) => pack(app.pull(s, after).await?.0),
        Call::Sync(after, ids) => {
            let (inventory, rooms, profiles, (deliveries, more)) = tokio::try_join!(
                app.inventory(s),
                app.rooms(s, None),
                app.profiles(ids),
                app.pull(s, after),
            )?;
            // One new sender normally dominates the first-message path.
            // Leave the rest of the frame budget for paginated deliveries.
            let initial = match deliveries.iter().find(|d| d.packet.body.header.index == 0) {
                Some(row) => Some(app.materials(s, row.packet.body.header.period).await?),
                None => None,
            };
            pack(SyncPage {
                inventory,
                rooms,
                profiles,
                more,
                initial,
                deliveries,
            })
        }
        Call::Materials(id) => pack(app.materials(s, id).await?),
        Call::Roster(id, hash, head) => pack(app.roster(s, id, hash, head).await?),
        _ => return Err(unauthorized()),
    };
    Ok(value)
}

fn unit(_: ()) -> Vec<u8> {
    pack(())
}

async fn notify(State(app): State<App>, headers: HeaderMap, upgrade: WebSocketUpgrade) -> Response {
    let result = async {
        let token = bearer(&headers)?;
        app.authorize(token).await?.device()?;
        Ok(upgrade
            .max_message_size(256)
            .max_frame_size(256)
            .on_upgrade(move |socket| socket_loop(socket, app, token)))
    }
    .await;
    result.unwrap_or_else(error)
}

async fn socket_loop(mut socket: WebSocket, app: App, token: Token) {
    let mut notifications = app.notify.subscribe();
    let Ok(session) = app.authorize(token).await else {
        return;
    };
    let period = Duration::from_secs(20);
    let mut ping = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
    let hint = Message::Binary(pack(Hint::Sync).into());
    if socket.send(hint.clone()).await.is_err() {
        return;
    }
    loop {
        let outbound = tokio::select! {
            changed=notifications.recv()=>match changed {
                Ok(users) if !users.contains(&session.user)=>continue,
                Err(RecvError::Closed)=>break,
                _=>hint.clone(),
            },
            _=ping.tick()=>Message::Ping(body::Bytes::new()),
            _=tokio::time::sleep(Duration::from_secs(session.expires.saturating_sub(now())))=>break,
            frame=socket.recv()=>match frame {
                Some(Ok(Message::Pong(_) | Message::Ping(_)))=>continue,
                _=>break
            }
        };
        if let Err(error) = app.authorize(token).await {
            // Losing a bearer to Valkey restart or normal expiry is recoverable.
            // Only tell the client to lock when the device grant itself has ended.
            if session.expires > now()
                && error.is::<Failure>()
                && session.check(&app).await.is_err_and(|e| e.is::<Failure>())
            {
                let _ = socket
                    .send(Message::Binary(pack(Hint::SignedOut).into()))
                    .await;
            }
            break;
        }
        if socket.send(outbound).await.is_err() {
            break;
        }
    }
    let _ = socket.send(Message::Close(None)).await;
}

async fn health(State(app): State<App>) -> Response {
    let check = async {
        sqlx::query("SELECT 1").execute(&app.db).await?;
        let _: String = redis::cmd("PING").query_async(&mut app.kv.clone()).await?;
        Ok(reply(StatusCode::OK, pack(PROTOCOL)))
    }
    .await;
    check.unwrap_or_else(error)
}

async fn shutdown() {
    #[cfg(unix)]
    {
        let mut term =
            signal::unix::signal(signal::unix::SignalKind::terminate()).expect("SIGTERM");
        tokio::select! { _=signal::ctrl_c()=>(), _=term.recv()=>() }
    }
    #[cfg(windows)]
    {
        let mut close = signal::windows::ctrl_close().expect("console close handler");
        let mut stop = signal::windows::ctrl_break().expect("console break handler");
        tokio::select! { _=signal::ctrl_c()=>(), _=close.recv()=>(), _=stop.recv()=>() }
    }
}

pub async fn serve(app: App, listen: SocketAddr) -> Result<()> {
    let listener = TcpListener::bind(listen).await?;
    tracing::info!(address=%listener.local_addr()?,"chatd ready");
    let db = app.db.clone();
    tokio::spawn(async move {
        let mut timer = tokio::time::interval(Duration::from_secs(3600));
        loop {
            timer.tick().await;
            if sqlx::query(
                "DELETE FROM uploads WHERE NOT committed AND updated_at<now()-interval '24 hours'",
            )
            .execute(&db)
            .await
            .is_err()
            {
                tracing::warn!("could not clean staged attachments");
            }
            if sqlx::query(
                "DELETE FROM batches WHERE NOT committed AND created_at<now()-interval '24 hours'",
            )
            .execute(&db)
            .await
            .is_err()
            {
                tracing::warn!("could not clean staged distributions");
            }
        }
    });
    let router = Router::new()
        .route(RPC, post(rpc))
        .route(NOTIFY, get(notify))
        .route("/healthz", get(health))
        .fallback(|| async { error(missing()) })
        .layer(DefaultBodyLimit::max(MAX_FRAME))
        .with_state(app);
    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown())
        .await?;
    Ok(())
}

pub async fn check(listen: SocketAddr) -> Result<()> {
    use http_body_util::{BodyExt, Empty, Limited};
    use hyper::{Request, client::conn::http1};
    use hyper_util::rt::TokioIo;
    let stream = tokio::net::TcpStream::connect(listen).await?;
    let (mut sender, connection) = http1::handshake(TokioIo::new(stream)).await?;
    tokio::spawn(connection);
    let request = Request::get("/healthz")
        .header(header::HOST, listen.to_string())
        .body(Empty::<body::Bytes>::new())?;
    let response = sender.send_request(request).await?;
    ensure!(
        response.status() == StatusCode::OK
            && response
                .headers()
                .get(header::CONTENT_TYPE)
                .is_some_and(|v| v == MEDIA),
        "relay is not ready"
    );
    let bytes = Limited::new(response.into_body(), 64)
        .collect()
        .await
        .map_err(|_| anyhow::anyhow!("invalid readiness response"))?
        .to_bytes();
    ensure!(bytes == pack(PROTOCOL), "unexpected relay version");
    println!("{PROTOCOL} ready");
    Ok(())
}
