//! Full recipient distribution. Use --nocapture to see actual transport sizes.
use anyhow::Result;
use chat_protocol::{api::Call, crypto::*, identity::*, message::*, ratchet::*, *};

#[test]
fn two_thousand_accounts() -> Result<()> {
    let origin = LocalKeys::fresh();
    let binding = Binding {
        id: Id::new(),
        room: Id::new(),
        actor: Actor {
            user: Id::new(),
            device: origin.id,
            head: random().into(),
        },
        room_head: random().into(),
        roster: random().into(),
        created: now(),
    };
    let mut distribution = Distribution::new(binding.clone());
    let mut sessions = Ratchets::default();
    let mut receivers = Vec::new();
    let own_archive = KemKey::random();
    distribution.add_account(
        binding.actor.user,
        binding.actor.head,
        &own_archive.public()?,
    )?;
    for _ in 1..MAX_MEMBERS {
        let id = Id::new();
        let archive = KemKey::random();
        let device = LocalKeys::fresh();
        let (prekey, private) = issue(&device, false)?;
        distribution.add_account(id, random().into(), &archive.public()?)?;
        distribution.add_device(
            &mut sessions,
            &device.device("terminal".into())?,
            Some(&prekey),
        )?;
        receivers.push((
            id,
            archive,
            device.id,
            Prekeys::from([(prekey.body.id, private)]),
        ));
    }
    let (mut sender, parts) = distribution.finish(&origin.key)?;
    let cert = sender.certificate.clone();
    assert_eq!(parts.len(), MAX_MEMBERS * 2 - 1);
    cert.verify("period", &origin.key.public()?)?;
    let batches = parts
        .chunks(MAX_PAGE)
        .map(|chunk| pack(Call::Stage(binding.id, chunk.to_vec())).len())
        .collect::<Vec<_>>();
    assert!(batches.iter().all(|n| *n <= MAX_FRAME));
    let text = Content::text("All hands")?;
    let packet = sender.encrypt(Id::new(), now(), &text)?;
    let large = sender.encrypt(Id::new(), now(), &Content::text(&"a".repeat(MAX_TEXT))?)?;
    let large_size = pack(Call::Post(Box::new(large.clone()), None, None)).len();
    assert!(large_size <= MAX_FRAME);
    let mut own = Receiver::new(
        cert.clone(),
        binding.actor.user,
        &own_archive,
        &parts[0],
        None,
    )?;
    assert_eq!(own.decrypt(&packet)?.content, text);
    assert_eq!(own.decrypt(&large)?.content.body.len(), MAX_TEXT);
    for ((id, archive, device, mut keys), chunk) in
        receivers.into_iter().zip(parts[1..].as_chunks::<2>().0)
    {
        let Parcel::Live(control) = &chunk[1].value else {
            panic!("missing live control")
        };
        chunk[1].verify(&cert.body.commitment)?;
        let mut ratchets = Ratchets::default();
        let (secret, update) =
            ratchets.prepare_receive(&binding.channel(device), control, &keys)?;
        update.commit(&mut ratchets, &mut keys);
        assert!(keys.is_empty());
        let mut receiver = Receiver::new(cert.clone(), id, &archive, &chunk[0], Some(secret))?;
        assert_eq!(receiver.decrypt(&packet)?.content, text);
    }
    eprintln!(
        "{} members · {} parts · {} requests · {} bytes uploaded · largest stage {} bytes · 1 MiB text POST {} bytes",
        MAX_MEMBERS,
        parts.len(),
        batches.len(),
        batches.iter().sum::<usize>(),
        batches.iter().max().unwrap(),
        large_size
    );
    Ok(())
}
