# The service's pipe, and how the tray trusts it

Status: dropped 2026-12-24 with the service ([ADR 0008](0008-elevated-extras-via-companion-service.md)), never built.

ADR 0008 decides the service: LocalSystem, per-machine installs only, serving the Elevated Extras over a named pipe. This ADR adds how its pipe is protected and how versions are checked, following ADR 0024.

- **The pipe is under `\\.\pipe\ProtectedPrefix\Administrators\`.** Only administrators and SYSTEM can create pipes there, so a user's process can't pretend to be the service. `tailscaled` listens there for the same reason (research 08). Its DACL admits interactive users, as ADR 0008 says.
- **The service checks its clients.** A client must be a tray: `GetNamedPipeClientProcessId` gives its PID, and its executable must be in the install folder and carry the service's own signature (`WinVerifyTrust`). An unsigned dev build checks only the folder. Each tray gets only its own user's data.
- **Versions work as in ADR 0024.** The same frozen Hello and protocol range; the tray is the client. An older service gives what it can, and the Panel says it is out of date; the tray never stops for it. The MSI stops and restarts the service on upgrade, so they normally match.
- **The command line never talks to the service.** It asks the tray, which merges in what the service gives.
