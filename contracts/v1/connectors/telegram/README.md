# Telegram Bot API update-page cases

These cases freeze the response-page behavior of the MIT-licensed Python
adapter at commit `4647f2cd9f79dbbcd168165d719f6ba1173f05f6`. Each response
was written with synthetic values and returned by an in-process HTTP mock.
The [reference license notice](REFERENCE-LICENSE) accompanies the cases.
The request carries an HTTP status, body text, offset and limit. The driver
reads one JSON request per line and returns one JSON reply per line. Each case
compares the entire result, including the raw provider fields retained in
unsupported rows.

The wire frame allows up to 6,291,712 bytes before the terminating LF. This
covers six bytes of JSON escaping per byte of a 1 MiB provider body plus 256
bytes for the request fields and whitespace. The decoder discards an overlong
frame through LF or EOF and emits one `frame_too_large` reply. A following
frame starts independently. A final frame within the limit may end at EOF.
The framing cases exercise the Rust executable's boundary.

Finite decimal and exponent tokens round to binary64 as in the Python
reference. Integer tokens keep their exact value and float tokens remain
distinct from integers. The Rust decoder returns `invalid_response` for a
number outside the finite binary64 range, even in an ignored field. The
Python reference can retain such a number as infinity and emit a non-JSON
token, so the overflow case specifies the Rust JSON boundary.

Run an offline decoder against the cases with the shared runner.

```sh
python3 scripts/conformance.py --case-directory contracts/v1/connectors/telegram/cases \
  --client telegram=/path/to/telegram-decoder
```

The decoder handles no credentials, sends no requests and persists no offset.
The contract exercises the Bot API response shape. The connector owns
identity selection, polling, delivery, cursor storage and retry scheduling.
