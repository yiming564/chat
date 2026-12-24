//! Run only from tests/integration.py --capacity with fresh local services.
use super::*;
use chat_protocol::api::Call;
use std::{
    env,
    process::Command,
    time::{Duration, Instant},
};

async fn member(base: &Path, url: &str, pos: usize) -> Result<Client> {
    let username = format!("Member{pos}");
    let code = Command::new(env::var("CHAT_TEST_ADMIN")?)
        .args(["register", &username])
        .env("TOKIO_WORKER_THREADS", "2")
        .output()?;
    ensure!(code.status.success(), "reservation failed for {username}");
    let password = random::<32>();
    Setup {
        directory: &base.join(&username),
        transport: Transport::new(url, None)?,
        username: &username,
        password: &password,
        device_name: "One".into(),
    }
    .activate(std::str::from_utf8(&code.stdout)?, &username)
    .await
}

/// Submit the same signed events as the interactive client. Defer downloads
/// until the complete log exists, as for devices that have been offline.
async fn change(client: &Client, room: Id, previous: Hash, action: Action) -> Result<Hash> {
    let event = Signed::new(
        "room-event",
        Event {
            room,
            previous: Some(previous),
            actor: client.actor()?,
            action,
        },
        &client.state.keys.key,
    )?;
    let head = hash("room-head", &event);
    let assigned: Id = client.api.call(Call::ChangeRoom(Box::new(event))).await?;
    ensure!(assigned == room, "wrong room");
    Ok(head)
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL and Valkey and honors the activation rate limit"]
async fn live_capacity() -> Result<()> {
    let addr: std::net::SocketAddr = env::var("CHAT_LISTEN")?.parse()?;
    ensure!(
        addr.ip().is_loopback() && env::var("CHAT_TEST_CAPACITY")? == "disposable",
        "use the integration harness"
    );
    let origin = format!("http://{addr}");
    let dir = tempfile::tempdir()?;
    let start = Instant::now();
    let mut owner = member(dir.path(), &origin, 0).await?;
    let id = owner.action(None, Action::Group("Capacity".into())).await?;
    let mut head = owner.room(id)?.head;
    let mut reader = None;
    // Keep under the public limit of 240 activations per minute.
    let mut pacing = tokio::time::interval(Duration::from_millis(275));
    pacing.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    for n in 1..=MAX_MEMBERS {
        pacing.tick().await;
        let guest = member(dir.path(), &origin, n)
            .await
            .with_context(|| format!("register {n}"))?;
        let invite = Action::Invite(Target::from(&guest.me()?.directory.identity));
        let invitation = change(&owner, id, head, invite).await;
        if n == MAX_MEMBERS {
            let err = invitation.expect_err("the 2,001st member should not fit");
            assert_eq!(
                err.downcast_ref::<HttpError>()
                    .map(|failure| failure.status),
                Some(400)
            );
            break;
        }
        head = change(&guest, id, invitation?, Action::Accept).await?;
        if n == 1 {
            reader = Some(guest);
        }
        if (n + 1) % 100 == 0 {
            eprintln!(
                "{} accounts joined in {:.1}s",
                n + 1,
                start.elapsed().as_secs_f32()
            );
        }
    }
    let mut reader = reader.unwrap();
    owner.sync().await?;
    ensure!(
        owner.room(id)?.head == head && owner.room(id)?.members.len() == MAX_MEMBERS,
        "unexpected final room state"
    );
    let synced = Instant::now();
    let first = owner.send(id, "First distribution").await?;
    let second = owner.send(id, "Same sending period").await?;
    let sent = Instant::now();
    assert_eq!(reader.sync().await?, 2);
    let messages = reader.history(id, 0, 2)?;
    assert_eq!((messages[0].id, messages[1].id), (first, second));
    assert_eq!(messages[1].content.display()?, "Same sending period");
    eprintln!(
        "PASS  full roster verified · two sends {:.2}s · cold reader sync {:.2}s · total {:.2}s",
        sent.duration_since(synced).as_secs_f32(),
        sent.elapsed().as_secs_f32(),
        start.elapsed().as_secs_f32()
    );
    Ok(())
}
