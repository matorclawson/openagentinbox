# Chaperone intervention cards in conversations

The first slice lets a desk operator open a Chaperone intervention from its conversation, review the pending action, continue to Chaperone's approval page, and return to the same message to see the outcome. This design targets the chronological message view in [OpenAgentInbox #114](https://github.com/rodriveracom/openagentinbox/pull/114).

## Contracts to pin

Pin the producer's async envelope, approval card schema, and `@chaperone/cards` release together. Before enabling real delivery, get producer fixtures for a pending intervention, expiry, and a terminal outcome, plus the documented approval-page route and update ordering. Record the contract and package versions with the fixtures.

Chaperone's [scaffold PR](https://github.com/rodriveracom/chaperone/pull/1) vendors a closed Zeocore approval schema with an approval ID, request digest, operation ID, preview, state and expiry. Its contract notes identify gaps for risk class, idempotency key and signed challenge. Use the Chaperone-owned async contract when it is available. Keep bearer challenges within the producer's approval flow and keep fixture-only fields out of the public inbox API.

The [structured mail proposal](https://github.com/rodriveracom/openagentinbox/pull/111) concerns ledger delivery. Its current proposed routing is specific to `ledger-export`. Card delivery needs its own authorization and audience rules.

## Delivery and rendering

- Admit cards from a provisioned Chaperone producer bound to the destination workspace and audience. Validate the schema and payload bounds in Go through the shared message handling path. Persist the validated display projection with the message in the acceptance transaction. Bind updates to the same producer, audience and card identity, and use the producer's revision to ignore duplicates and late updates.
- Gate the optional card projection behind the existing message-detail authorization and apply the producer's display grant as well. Keep the normal message body as the fallback for plain mail, earlier clients and unsupported card revisions. A body, attachment, or email header containing card-shaped JSON remains ordinary message content.
- Render the projection in the expanded `ConversationMessage` and its message permalink. Load the shared React package only for an eligible card. Keep the message and a readable status visible during loading or if the renderer fails.
- Show the preview, expiry, and latest known outcome. Offer a link to the configured Chaperone approval origin only while the server reports the action as eligible. The link opens one authenticated producer flow. Chaperone verifies the actor and the decision against the outstanding operation. The inbox records the producer's reported result.
- Refresh visible card detail through the existing workspace live cursor after a committed update. Coalesce refreshes for expanded cards and discard late responses after navigation. Revalidate on reopening the message and returning from the approval page. Show expiry at the deadline and show an outcome after it arrives from the producer. Keep updates on the original message so its permalink remains stable.

## Acceptance

| Case | Expected result |
| --- | --- |
| Pending card in a thread and its permalink | Same summary, expiry, and accessible approval link in each view |
| Chaperone decision arrives while the thread is open | The original card shows the new status and loses its pending action without a reload |
| Expiry, duplicate result, or late pending update | Expiry disables the action and late updates leave the newer state intact |
| Unsupported version, renderer load failure, or JSON pasted into a message | The message body remains readable and provides no card controls |
| Revoked producer, unrelated viewer, or out-of-scope read grant | No card projection or approval action is exposed |
| HTTP and MCP delivery of the same producer fixture | Identical validation and replay behavior, with one inbox message |

Run the daemon gate on admitted Linux ARM64 and the signed-fixture web gate on ENG-UK using the repository's verification venues. Exercise the two browser entry points against the same disposable Chaperone fixture. [Verification venues](../../RUN.md)
