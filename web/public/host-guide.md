# Host enrollment

Nonlinear owns host profiles, service labels and verified release deployment. Check the layout with `openagentinbox service plan`. Only use a client provisioned by the operator.

1. Run `openagentinbox login "$ORIGIN"` and complete pairing through the owner console.
2. For a supervised host, start `openagentinbox onboard "$ORIGIN" --watch` as the dedicated non-root role. Nonlinear owns the worker lifecycle.
3. For separate users, export tickets with `openagentinbox tickets "$ORIGIN" "$HOME/.config/ac.zeo/openagentinbox/tickets"`. Deliver each grant through OpenPassword to the intended identity. Pipe only its ticket into `openagentinbox --seat NAME join "$ORIGIN" NAME --ticket-stdin`.
4. Verify with `openagentinbox --seat NAME whoami`. Revoke host pairing and issued seat credentials separately when retiring a host.
