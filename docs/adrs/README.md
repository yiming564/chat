# Architecture decision records

[简体中文](../zh-CN/adrs/README.md)

Use an ADR to explain a choice that affects future work, such as a public interface, storage model, or dependency that would be costly to replace.

## Decision index

| Decision | First release | Superseded by |
| --- | --- | --- |
| [0001 — Room encryption](0001-room-encryption.md) | 0.1.0 | |
| [0002 — Account and device trust](0002-device-trust.md) | 0.1.0 | [0006](0006-registration-and-login.md) |
| [0003 — Hybrid messaging suite and archive](0003-hybrid-messaging.md) | 0.1.0 | |
| [0004 — Membership and delivery](0004-membership-and-delivery.md) | 0.1.0 | |
| [0005 — Service and terminal stack](0005-service-and-terminal.md) | 0.1.0 | [0008](0008-terminal-interaction.md) |
| [0006 — Email registration and password login](0006-registration-and-login.md) | 0.2.0 | [0013](0013-online-unlock.md) |
| [0007 — Encrypted attachments](0007-encrypted-attachments.md) | 0.2.0 | |
| [0008 — Localized terminal and image negotiation](0008-terminal-interaction.md) | 0.2.0 | [0009](0009-original-reader.md) |
| [0009 — Original attachments in a native terminal reader](0009-original-reader.md) | 0.3.0 | [0010](0010-message-actions.md) |
| [0010 — Local selection and encrypted message references](0010-message-actions.md) | 0.4.0 | [0011](0011-async-delivery.md) |
| [0011 — Asynchronous delivery and read receipts](0011-async-delivery.md) | 0.5.0 | |
| [0012 — Client updates from GitHub](0012-client-updates.md) | 0.5.0 | |
| [0013 — Online unlock and local history](0013-online-unlock.md) | Unreleased | |

## Recording a decision

1. Copy the [template](TEMPLATE.md) to `NNNN-short-title.md`. Start at `0001` and use the next unused number. Match the title and filename to the same decision.
2. Describe the constraints, alternatives, decision, and consequences. Link the relevant specs or plans.
3. Add a link to the decision in the index above. Set **First release** to `Unreleased` and leave **Superseded by** empty.

## Release boundary

An ADR is freely editable until the first [release commit](../releases.md) that contains it. Ordinary Git commits do not freeze it. Record its first version in the index as part of that release commit.

From that commit onward, keep the original file and path unchanged, even for corrections or status updates. This takes effect locally, before any tag or push. The index and template remain editable.

## Superseding a released decision

Create a new ADR with the next number. Link to the old ADR in **Supersedes**, explain what changed, and describe any migration. In the index, link the old row's **Superseded by** cell to the new ADR and add the new row.

For example, if ADR-0007 replaces ADR-0003, the new file links back to ADR-0003 and the index points readers forward to ADR-0007. ADR-0003 stays intact.
