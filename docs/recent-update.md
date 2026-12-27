# kame-shell Recent Update (v0.2.60)

## Summary

- **Status overview:** A new `kame status` command shows the state of all nodes, workers, and projects in one place.
- **Voice tools:** Live voice has more stable capture and a quota tool. Leaked tool-code text is filtered out, and queued messages collapse together.
- **Discord:** Live status is shown in Discord, and replies send a ping.
- **Overlay fix:** Clicking the character again now collapses the mini window.
- **Release:** Version bumped to 0.2.60.

## Details

| Area | Change |
| --- | --- |
| CLI | New `status` command and status view |
| Core | New overview module that gathers the status data |
| Voice | Quota tool, steadier live capture, cleaner output |
| Discord | Live status updates and reply ping |
| Overlay | Mini window collapses on a second click |

## Commits

- `ee23394` fix(overlay): collapse the mini window when the character is clicked again
- `d0dfd68` chore: release 0.2.60
- `1fae630` feat: unified status overview, voice tools, Discord live status and reply ping
