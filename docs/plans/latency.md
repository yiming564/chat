# Messaging latency and read receipts

[简体中文](../zh-CN/plans/latency.md)

## Measurement

Run `python3 tests/integration.py --native --wan --bin-dir target/release` after a release build. [The fixture](../../tests/wan.py) uses two real terminal clients with independent, rate-limited loopback links to a temporary relay. It measures elapsed time from Enter to the local timeline, the successful Post response at the sender, and the other terminal's timeline. The editor and sidebar do not count. The default link adds 120 ms RTT and limits upload to 5 Mbps and download to 20 Mbps per client. This models propagation and serialization on established connections. It does not model Internet routing, loss or TLS setup.

The 0.4.1 baseline took 1,368 ms locally, 751 ms to acknowledge and 1,368 ms at the peer, with 15 sender and 5 recipient RPCs per message (medians over five warm sends). A new sender period took 1,787 / 1,032 / 1,788 ms.

## Results

| Build and link | Local echo | HTTP confirmation | Peer timeline | Sender / receiver RPCs |
| --- | ---: | ---: | ---: | ---: |
| 0.4.1, 120 ms RTT | 1,368 ms | 751 ms | 1,368 ms | 15 / 5 |
| Asynchronous, 120 ms RTT | 1.2 ms | 258 ms | 387 ms | 3 / 1 |
| Asynchronous, 220 ms RTT, 2 / 8 Mbps | 0.5 ms | 466 ms | 697 ms | 3 / 1 |

Five warm sends per row, with the peer unfocused to measure receipt traffic separately. On the default link the first send took 0.6 / 412 / 550 ms. These measurements cover the local fixture. Keep the distinction between local feedback and delivery when comparing results.

Use `--wan-checks` to hold inbox, roster, publication, directory, prekey and chunk responses independently. The test verified navigation, six ordered messages without duplicates, one coalesced read receipt after focus returned, and two-way conversation during upload. A send interrupted a stalled profile lookup and the signed profile refreshed on the next pass. A newly linked device sent a message before its prekey response arrived. Both directions succeeded.

Three consecutive 1 MiB messages tested the byte limit on a synchronization page. One sync fetched all three, and opening an older page sent no read receipt. The integration checks also covered lost replies, stale rosters, corrupt deliveries, encrypted recovery, local HTTPS and WebSocket reconnects.

The full local capacity check verified 2,000 accounts, rejection of the next invite, 4,000 inbox entries and one distribution for two messages. Sending took 1.47 s and a cold reader took 1.16 s on loopback without shaping. Both directions of the 0.4.1 relay/client compatibility check passed, as did the local profile upgrade with an old image and an older peer.

## Design

- Remove repeated sequential network reads while preserving account and room verification, ratchet ordering and durable retries of identical ciphertext.
- Keep typing, navigation, sending and downloads responsive during synchronization. Distinguish local queueing from relay acknowledgement and verified read receipts.
- Coalesce encrypted read markers for a focused, current timeline or explicit latest CLI history. One other reader suffices in a group. Never count hidden control traffic as visible content.
- Check delayed reads, bursts, transfer overlap, reconnects and receipt boundaries with isolated profiles.
