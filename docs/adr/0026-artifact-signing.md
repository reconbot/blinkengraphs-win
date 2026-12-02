# Releases are signed by Azure Artifact Signing from CI

Unsigned builds make SmartScreen warn on every download, and ADR 0025's service will trust only clients signed as it is. The owner chose Azure Artifact Signing over SignPath (free, but published as "SignPath Foundation") and an OV certificate (a hardware-bound key that CI can't hold).

- **What is signed:** both exes before they go into the MSI, then the MSI. The portable zip holds the signed exes. Every release and every prerelease (ADR 0027); never PR builds, which can't reach Azure.
- **No stored secret.** The release workflow's build job runs in the `release` environment. A user-assigned managed identity trusts an OIDC token from that environment of this repository alone (a federated credential), and holds only *Artifact Signing Certificate Profile Signer*. A managed identity rather than an app registration: it lives with the signing account, and has no secret to leak or rotate. The environment accepts only `main` and `v*` tags.
- **Off until set up.** Signing runs when the environment's `SIGNING_ACCOUNT` variable is set; until then builds are unsigned, as before. With it set, the job fails unless each signature is valid and timestamped.
- **Publisher:** the validated individual identity of the owner. It appears on every download.

Setup: `docs/signing.md`.
