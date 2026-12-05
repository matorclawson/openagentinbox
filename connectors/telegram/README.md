# Offline Telegram decoder

This executable reads and writes JSON lines. It decodes the Telegram Bot API
response page, with no provider access or inbox storage. Use
`make verify-telegram` on the [verification venue](../../RUN.md).
To exercise a prebuilt decoder, run the
[version 1 contract cases](../../contracts/v1/connectors/telegram/README.md)
with the executable as the client. The case directory carries the Python
reference's license notice.

The decoder's 768-container ceiling for the full response envelope differs
from the Python runtime parser's ceiling. The separate 255-container limit
inside an individual update matches the frozen reference cases.

The parser budgets 16 MiB of cumulative JSON slices for descent. A slice is
charged before its children are scanned. The fixed budget bounds scan work
separately from the 1 MiB provider body limit and 768-level depth limit.
