# Telegram Bot API update-page cases

These cases freeze the response-page behavior of the MIT-licensed Python
adapter at commit `4647f2cd9f79dbbcd168165d719f6ba1173f05f6`. Each response
was written with synthetic values and returned by an in-process HTTP mock.
The [reference license notice](REFERENCE-LICENSE) accompanies the cases.
The request carries an HTTP status, body text, offset and limit. The driver
reads one JSON request per line and returns one JSON reply per line. Each case
compares the entire result, including the raw provider fields retained in
unsupported rows.

Run an offline decoder against the five cases and 28 steps with the shared runner.

```sh
python3 scripts/conformance.py --case-directory contracts/v1/connectors/telegram/cases \
  --client telegram=/path/to/telegram-decoder
```

The decoder handles no credentials, sends no requests and persists no offset.
The contract exercises the Bot API response shape. The connector owns
identity selection, polling, delivery, cursor storage and retry scheduling.
