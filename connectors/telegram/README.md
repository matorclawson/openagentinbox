# Offline Telegram decoder

Run `openagentinbox telegram decode` for JSON lines without storage or provider access. The polling worker is `openagentinbox worker telegram`.

The decoder's 768-container ceiling for the full response envelope differs
from the Python runtime parser's ceiling. The separate 255-container limit
inside an individual update matches the frozen reference cases.

The parser budgets 16 MiB of cumulative JSON slices for descent. A slice is
charged before its children are scanned. The fixed budget bounds scan work
separately from the 1 MiB provider body limit and 768-level depth limit.
